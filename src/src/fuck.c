/* fuck - fix a command line you typed wrong.
 *
 *   fuck [MODE]... --line LINE     print LINE corrected
 *   fuck init                      print the bash/zsh function that uses it
 *
 * Modes (none means command, sub, flags and argument together):
 *   command   a mistyped program becomes the closest executable in PATH;
 *             "git git push" loses the repeat, "cd.." becomes "cd .."
 *   sub       a mistyped subcommand (git brnch, cargo buid) becomes the
 *             closest one the program lists
 *   flags     a mistyped --flag becomes the closest one in the program's help
 *   argument  a path that does not exist becomes the closest existing one
 *   sudo      puts sudo in front
 *   trash     rm becomes trash and its -r -f flags go
 *
 * Unlike thefuck it never runs the failed command again: the fixes come from
 * PATH, the help of the program (run with --help, never with your arguments)
 * and the directory listings. It prints the new line (what changed goes to
 * stderr) and exits 0, or exits 1 when there is nothing to fix. Running the
 * line is up to the shell function of `fuck init`, which asks first.
 * Only the first simple command is read; everything from the first unquoted
 * | & ; < > ( ) on is copied as it was. */

#include <ctype.h>
#include <dirent.h>
#include <fcntl.h>
#include <limits.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define MAXTOK 64
#define MAXSTR 4096
#define HELPMAX 262144
#define OPS "|&;<>()"

enum { M_CMD = 1, M_FLAGS = 2, M_ARGS = 4, M_SUB = 8, M_SUDO = 16, M_TRASH = 32 };

typedef struct { size_t s, e; char *val; char *rep; int dyn, del, raw; } Tok;

static Tok tok[MAXTOK];
static int ntok;
static char *fl[MAXSTR], *sub[MAXSTR];
static int nfl, nsub;
extern char **environ;

static void *xmalloc(size_t n)
{
    void *p = malloc(n ? n : 1);
    if (!p) { perror("fuck"); exit(2); }
    return p;
}

static char *xstrdup(const char *s) { return strcpy(xmalloc(strlen(s) + 1), s); }

/* ------------------------------------------------------------ distance */

/* Optimal string alignment distance: swapping two neighbours costs 1, so
 * "gti" is one step from "git". A word over 255 chars is never close. */
static int dist(const char *a, const char *b, int icase)
{
    static int d[3][258];
    char x[256], y[256];
    size_t la = strlen(a), lb = strlen(b), i, j;
    int *p2 = d[0], *p1 = d[1], *cur = d[2], *t;

    if (la > 255 || lb > 255) return 99;
    for (i = 0; i <= la; i++) x[i] = icase ? (char)tolower((unsigned char)a[i]) : a[i];
    for (j = 0; j <= lb; j++) y[j] = icase ? (char)tolower((unsigned char)b[j]) : b[j];
    for (j = 0; j <= lb; j++) p1[j] = (int)j;
    for (i = 1; i <= la; i++) {
        cur[0] = (int)i;
        for (j = 1; j <= lb; j++) {
            int v = p1[j] + 1;
            if (cur[j - 1] + 1 < v) v = cur[j - 1] + 1;
            if (p1[j - 1] + (x[i - 1] != y[j - 1]) < v) v = p1[j - 1] + (x[i - 1] != y[j - 1]);
            if (i > 1 && j > 1 && x[i - 1] == y[j - 2] && x[i - 2] == y[j - 1] && p2[j - 2] + 1 < v) v = p2[j - 2] + 1;
            cur[j] = v;
        }
        t = p2; p2 = p1; p1 = cur; cur = t;
    }
    return p1[lb];
}

/* how far a typo may be from the right word */
static int limit(size_t len) { return len < 4 ? 1 : 2; }

/* the one string of ARR closest to W; NULL when none is near or two are as near */
static char *closest(char **arr, int n, const char *w, int icase)
{
    int i, bd = limit(strlen(w)) + 1, ties = 0;
    const char *best = NULL;

    for (i = 0; i < n; i++) {
        int dd = dist(w, arr[i], icase);
        if (dd < bd) { bd = dd; best = arr[i]; ties = 0; }
        else if (dd == bd && best) ties++;
    }
    return best && ties == 0 ? xstrdup(best) : NULL;
}

/* ------------------------------------------------------------ tokens */

static void tokenize(const char *l)
{
    size_t i = 0, n = strlen(l);

    ntok = 0;
    for (;;) {
        Tok *t;
        char *v, q = 0;
        size_t vl = 0;

        while (i < n && isspace((unsigned char)l[i])) i++;
        if (i >= n || strchr(OPS, l[i]) || ntok == MAXTOK) break;
        t = &tok[ntok];
        memset(t, 0, sizeof *t);
        v = xmalloc(n - i + 1);
        t->s = i;
        while (i < n) {
            char c = l[i];
            if (q) {
                if (c == q) { q = 0; i++; continue; }
                if (q == '"' && c == '\\' && i + 1 < n) { v[vl++] = l[i + 1]; i += 2; continue; }
                if (q == '"' && (c == '$' || c == '`')) t->dyn = 1;
                v[vl++] = c; i++;
                continue;
            }
            if (isspace((unsigned char)c) || strchr(OPS, c)) break;
            if (c == '\'' || c == '"') { q = c; i++; continue; }
            if (c == '\\' && i + 1 < n) { v[vl++] = l[i + 1]; i += 2; continue; }
            if (strchr("$`*?[{!", c) || (c == '~' && !(vl == 0 && (l[i + 1] == '/' || !l[i + 1])))) t->dyn = 1;
            v[vl++] = c; i++;
        }
        v[vl] = 0;
        t->val = v;
        t->e = i;
        ntok++;
    }
}

/* the word as the shell must read it back */
static char *quote(const char *s)
{
    size_t i, n = strlen(s), o = 0;
    int safe = n > 0;
    char *r = xmalloc(4 * n + 3);

    for (i = 0; i < n && safe; i++) {
        unsigned char c = (unsigned char)s[i];
        if (!(isalnum(c) || strchr("._/+:=,@%-", c) || (c == '~' && i == 0 && (n == 1 || s[1] == '/')))) safe = 0;
    }
    if (safe) return strcpy(r, s);
    r[o++] = '\'';
    for (i = 0; i < n; i++) {
        if (s[i] == '\'') { memcpy(r + o, "'\\''", 4); o += 4; }
        else r[o++] = s[i];
    }
    r[o++] = '\'';
    r[o] = 0;
    return r;
}

/* ------------------------------------------------------------ programs */

static const char *builtins[] = {
    "cd", "echo", "export", "source", ".", "alias", "unalias", "type", "set", "unset", "exit", "history", "fg",
    "bg", "jobs", "read", "eval", "exec", "ulimit", "umask", "wait", "trap", "pushd", "popd", "dirs", "builtin",
    "command", "declare", "local", "shift", "return", "test", "[", "true", "false", "printf", "pwd", "kill",
    "hash", "let", "shopt", "bind", "complete", "fc", "getopts", "times", "disown", "suspend", "enable", "help",
    "mapfile", "readarray", "typeset", "if", "then", "else", "fi", "for", "while", "do", "done", "case", "esac",
    "time", "function", "select", "until", NULL
};

static int in(const char **set, const char *c)
{
    int i;
    for (i = 0; set[i]; i++) if (!strcmp(set[i], c)) return 1;
    return 0;
}

static int is_exec(const char *path)
{
    struct stat st;
    return stat(path, &st) == 0 && S_ISREG(st.st_mode) && access(path, X_OK) == 0;
}

/* full path of NAME in PATH (or NAME itself when it has a slash) */
static int which(const char *name, char *out)
{
    char *pth, *dir, *save = NULL;
    const char *env = getenv("PATH");

    if (strchr(name, '/')) {
        if (strlen(name) >= PATH_MAX || !is_exec(name)) return 0;
        strcpy(out, name);
        return 1;
    }
    pth = xstrdup(env && *env ? env : "/usr/bin:/bin");
    for (dir = strtok_r(pth, ":", &save); dir; dir = strtok_r(NULL, ":", &save)) {
        if (snprintf(out, PATH_MAX, "%s/%s", *dir ? dir : ".", name) < PATH_MAX && is_exec(out)) { free(pth); return 1; }
    }
    free(pth);
    return 0;
}

/* closest executable in PATH; of equally close ones the first alphabetically */
static char *closest_cmd(const char *name)
{
    char *pth, *dir, *save = NULL, best[NAME_MAX + 1] = "";
    const char *env = getenv("PATH");
    int bd = limit(strlen(name)) + 1, have = 0;

    pth = xstrdup(env && *env ? env : "/usr/bin:/bin");
    for (dir = strtok_r(pth, ":", &save); dir; dir = strtok_r(NULL, ":", &save)) {
        DIR *d = opendir(*dir ? dir : ".");
        struct dirent *e;
        if (!d) continue;
        while ((e = readdir(d))) {
            char full[PATH_MAX];
            int dd;
            if (e->d_name[0] == '.') continue;
            dd = dist(name, e->d_name, 0);
            if (dd > bd || (dd == bd && (!have || strcmp(e->d_name, best) >= 0))) continue;
            if (snprintf(full, sizeof full, "%s/%s", *dir ? dir : ".", e->d_name) >= (int)sizeof full || !is_exec(full)) continue;
            bd = dd;
            have = 1;
            snprintf(best, sizeof best, "%s", e->d_name);
        }
        closedir(d);
    }
    free(pth);
    return have ? xstrdup(best) : NULL;
}

/* ------------------------------------------------------------ help text */

static int has(char **arr, int n, const char *s)
{
    int i;
    for (i = 0; i < n; i++) if (!strcmp(arr[i], s)) return 1;
    return 0;
}

static void add(char **arr, int *n, const char *s, size_t len)
{
    char *f;
    if (*n == MAXSTR || len < 2 || len > 64) return;
    f = xmalloc(len + 1);
    memcpy(f, s, len);
    f[len] = 0;
    if (has(arr, *n, f)) { free(f); return; }
    arr[(*n)++] = f;
}

static void clear_sets(void)
{
    while (nfl) free(fl[--nfl]);
    while (nsub) free(sub[--nsub]);
}

static void scan_flags(const char *t, size_t n)
{
    size_t i, j, k;
    for (i = 0; i < n; i++) {
        if (t[i] != '-' || (i && !strchr(" \t\n,[|(<{", t[i - 1]))) continue;
        j = i + 1;
        if (j < n && t[j] == '-') {
            j++;
            if (j >= n || !isalpha((unsigned char)t[j])) { i = j; continue; }
            for (k = j; k < n && (isalnum((unsigned char)t[k]) || t[k] == '-' || t[k] == '_'); k++) ;
            while (k > j && t[k - 1] == '-') k--;
            add(fl, &nfl, t + i, k - i);
            i = k;
        } else if (j < n && isalnum((unsigned char)t[j])) {
            for (k = j; k < n && isalnum((unsigned char)t[k]); k++) ;
            if (k - j == 1) add(fl, &nfl, t + i, 2);
            else {
                size_t m;
                add(fl, &nfl, t + i, k - i); /* find style: -name */
                for (m = j; m < k; m++) { char s[3] = { '-', t[m], 0 }; add(fl, &nfl, s, 2); }
            }
            i = k;
        }
    }
}

/* subcommands: an indented word that has a description after it, as in
 *   "    build, b    Compile ..."  or  "  list-paths [PATTERN]  List ..." */
static void scan_subs(const char *t, size_t n)
{
    size_t i = 0;
    while (i < n) {
        size_t e = i, k = i, ind;
        while (e < n && t[e] != '\n') e++;
        while (k < e && t[k] == ' ') k++;
        ind = k - i;
        while (ind >= 1 && ind <= 8 && k < e) {
            size_t w = k;
            while (k < e && (islower((unsigned char)t[k]) || isdigit((unsigned char)t[k]) || t[k] == '-' || t[k] == '_')) k++;
            if (k - w < 2 || !islower((unsigned char)t[w])) break;
            if (k < e && t[k] == ',' && k + 1 < e && t[k + 1] == ' ') { add(sub, &nsub, t + w, k - w); k += 2; continue; }
            if (k == e || (k + 1 < e && t[k] == ' ' && (t[k + 1] == ' ' || t[k + 1] == '[' || t[k + 1] == '<')) || t[k] == '\t')
                add(sub, &nsub, t + w, k - w);
            break;
        }
        i = e + 1;
    }
}

/* run PATH A1 [A2] and collect its output; two seconds at most */
static size_t run_help(const char *path, const char *a1, const char *a2, char *buf)
{
    int pf[2], nul;
    pid_t pid;
    size_t n = 0;
    time_t end = time(NULL) + 2;

    if (pipe(pf) < 0) return 0;
    pid = fork();
    if (pid < 0) { close(pf[0]); close(pf[1]); return 0; }
    if (pid == 0) {
        char *av[4] = { (char *)path, (char *)a1, (char *)a2, NULL };
        setpgid(0, 0);
        nul = open("/dev/null", O_RDONLY);
        if (nul >= 0) dup2(nul, 0);
        dup2(pf[1], 1);
        dup2(pf[1], 2);
        close(pf[0]);
        setenv("TERM", "dumb", 1);
        setenv("PAGER", "cat", 1);
        setenv("GIT_PAGER", "cat", 1);
        execv(path, av);
        _exit(127);
    }
    setpgid(pid, pid);
    close(pf[1]);
    while (n < HELPMAX - 1) {
        struct pollfd p = { pf[0], POLLIN, 0 };
        long left = (long)(end - time(NULL)) * 1000;
        ssize_t r;
        if (left <= 0 || poll(&p, 1, (int)left) <= 0) break;
        r = read(pf[0], buf + n, HELPMAX - 1 - n);
        if (r <= 0) break;
        n += (size_t)r;
    }
    close(pf[0]);
    kill(-pid, SIGKILL);
    waitpid(pid, NULL, 0);
    buf[n] = 0;
    return n;
}

/* the flags and subcommands of PATH, or of PATH SUBCOMMAND; git prints its help
 * with -h (--help would open the man page) and lists its commands itself */
static void load_help(const char *path, const char *name, const char *subcmd)
{
    char *buf = xmalloc(HELPMAX);
    int git = !strcmp(name, "git");
    const char *h = git ? "-h" : "--help";
    size_t n;

    clear_sets();
    n = subcmd ? run_help(path, subcmd, h, buf) : run_help(path, h, NULL, buf);
    scan_flags(buf, n);
    if (!subcmd) scan_subs(buf, n);
    if (nfl == 0 && nsub == 0 && !git) {
        n = subcmd ? run_help(path, subcmd, "-h", buf) : run_help(path, "-h", NULL, buf);
        scan_flags(buf, n);
        if (!subcmd) scan_subs(buf, n);
    }
    if (git && !subcmd) {
        char *p, *save = NULL;
        n = run_help(path, "--list-cmds=main,nohelpers", NULL, buf);
        for (p = strtok_r(buf, "\n", &save); p; p = strtok_r(NULL, "\n", &save)) add(sub, &nsub, p, strlen(p));
    }
    free(buf);
}

/* ------------------------------------------------------------ flags */

static void fix_flag(Tok *t)
{
    char *eq, *name, *cand = NULL, *w = xstrdup(t->val);
    const char *rest = "";
    size_t i;

    eq = w[1] == '-' ? strchr(w, '=') : NULL;
    if (eq) { rest = t->val + (eq - w); *eq = 0; }
    name = w;
    if (has(fl, nfl, name)) goto out;
    if (name[1] != '-') {
        char dbl[80];
        int all = 1;
        if (strlen(name) < 3 || strlen(name) > 70) goto out; /* -x: nothing to guess from */
        for (i = 1; name[i]; i++) { char s[3] = { '-', name[i], 0 }; if (!has(fl, nfl, s) && !isdigit((unsigned char)name[i])) all = 0; }
        if (all) goto out; /* -la: bundled short flags */
        snprintf(dbl, sizeof dbl, "-%s", name);
        if (has(fl, nfl, dbl)) cand = xstrdup(dbl);
        else {
            char *single[MAXSTR], *dd[MAXSTR];
            int ns = 0, nd = 0, k;
            for (k = 0; k < nfl; k++) { if (fl[k][1] == '-') dd[nd++] = fl[k]; else single[ns++] = fl[k]; }
            cand = closest(single, ns, name, 0);
            if (!cand) cand = closest(dd, nd, dbl, 0);
        }
    } else {
        char *dd[MAXSTR];
        int nd = 0, k;
        for (k = 0; k < nfl; k++) if (fl[k][1] == '-') dd[nd++] = fl[k];
        cand = closest(dd, nd, name, 0);
    }
    if (cand) {
        char *r = xmalloc(strlen(cand) + strlen(rest) + 1);
        strcpy(r, cand);
        strcat(r, rest);
        t->rep = r;
        free(cand);
    }
out:
    free(w);
}

/* ------------------------------------------------------------ arguments */

static const char *takes_files[] = {
    "cd", "ls", "cat", "less", "more", "head", "tail", "vim", "vi", "nvim", "nano", "emacs", "rm", "trash", "stat",
    "file", "wc", "bat", "xdg-open", "open", "cp", "mv", "chmod", "chown", "du", "tree", "source", ".", "code", "diff",
    "sort", "tar", "unzip", "zip", "gzip", "gunzip", "ln", "readlink", "realpath", "pushd", "strings", NULL
};
static const char *has_dest[] = { "cp", "mv", "ln", NULL };

/* the one entry of DIR closest to NAME, ignoring case */
static char *closest_entry(const char *dir, const char *name)
{
    DIR *d = opendir(dir);
    struct dirent *e;
    char *names[MAXSTR], *r;
    int n = 0, i;

    if (!d) return NULL;
    while ((e = readdir(d)) && n < MAXSTR) {
        if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, "..")) continue;
        names[n++] = xstrdup(e->d_name);
    }
    closedir(d);
    r = closest(names, n, name, 1);
    for (i = 0; i < n; i++) free(names[i]);
    return r;
}

/* walk P component by component and mend the ones that do not exist */
static char *fix_path(const char *p)
{
    char out[PATH_MAX] = "", cur[PATH_MAX] = ".";
    const char *s = p, *home = getenv("HOME");
    int changed = 0;

    if (p[0] == '/') { strcpy(out, "/"); strcpy(cur, "/"); s++; }
    else if (p[0] == '~' && (p[1] == '/' || !p[1])) {
        if (!home || strlen(home) >= PATH_MAX) return NULL;
        strcpy(out, "~/"); strcpy(cur, home);
        s += p[1] ? 2 : 1;
    }
    while (*s) {
        size_t cl = strcspn(s, "/");
        char comp[NAME_MAX + 1], next[PATH_MAX], *name;
        struct stat st;

        if (cl == 0) { s++; continue; }
        if (cl > NAME_MAX) return NULL;
        memcpy(comp, s, cl);
        comp[cl] = 0;
        if (snprintf(next, sizeof next, "%s/%s", cur, comp) >= (int)sizeof next) return NULL;
        if (!strcmp(comp, ".") || !strcmp(comp, "..") || lstat(next, &st) == 0) name = xstrdup(comp);
        else {
            name = closest_entry(cur, comp);
            if (!name) return NULL;
            changed = 1;
            if (snprintf(next, sizeof next, "%s/%s", cur, name) >= (int)sizeof next) { free(name); return NULL; }
        }
        if (*out && out[strlen(out) - 1] != '/') strcat(out, "/");
        if (strlen(out) + strlen(name) + 2 >= sizeof out) { free(name); return NULL; }
        strcat(out, name);
        strcpy(cur, next);
        free(name);
        s += cl;
        if (*s == '/') { s++; if (!*s) strcat(out, "/"); }
    }
    return changed ? xstrdup(out) : NULL;
}

/* ------------------------------------------------------------ main */

static const char init_code[] =
    "fuck() {\n"
    "  local line fixed ans\n"
    "  line=$(fc -ln -2 -2 2>/dev/null | sed 's/^[[:space:]]*//')\n"
    "  [ -n \"$line\" ] || { echo 'fuck: no earlier command' >&2; return 1; }\n"
    "  fixed=$(command fuck --line \"$line\" \"$@\") || return $?\n"
    "  printf '%s\\n' \"$fixed\" >&2\n"
    "  if [ \"${FUCK_YES:-0}\" != 1 ]; then\n"
    "    printf 'run it? [Y/n] ' >&2\n"
    "    read -r ans\n"
    "    case $ans in n | N | no) return 1 ;; esac\n"
    "  fi\n"
    "  if [ -n \"$ZSH_VERSION\" ]; then print -s -- \"$fixed\"; else history -s -- \"$fixed\"; fi\n"
    "  eval \"$fixed\"\n"
    "}\n";

static void usage(FILE *f)
{
    fputs("usage: fuck [command|sub|flags|argument|sudo|trash]... --line LINE\n"
          "       fuck init       print the bash/zsh function; use: eval \"$(fuck init)\"\n"
          "No mode means command, sub, flags and argument. Prints LINE corrected,\n"
          "exit 1 when there is nothing to fix. FUCK_YES=1 makes the function run it without asking.\n", f);
}

static void say(const char *what, const char *from, const char *to)
{
    fprintf(stderr, "fuck: %s %s -> %s\n", what, from, to);
}

static int mode_word(const char *a)
{
    if (!strcmp(a, "command") || !strcmp(a, "cmd")) return M_CMD;
    if (!strcmp(a, "flags") || !strcmp(a, "flag")) return M_FLAGS;
    if (!strcmp(a, "argument") || !strcmp(a, "arguments") || !strcmp(a, "args") || !strcmp(a, "arg")) return M_ARGS;
    if (!strcmp(a, "sub") || !strcmp(a, "subcommand") || !strcmp(a, "subcommands")) return M_SUB;
    if (!strcmp(a, "sudo")) return M_SUDO;
    if (!strcmp(a, "trash")) return M_TRASH;
    if (!strcmp(a, "all")) return M_CMD | M_FLAGS | M_ARGS | M_SUB;
    return 0;
}

/* first word after the program that is not a flag, or -1 */
static int first_plain(void)
{
    int i;
    for (i = 1; i < ntok; i++) if (tok[i].val[0] != '-' && !tok[i].dyn) return i;
    return -1;
}

int main(int argc, char **argv)
{
    const char *line = getenv("FUCK_LINE");
    int modes = 0, i, changed = 0, cmd_ok = 0, sudo = 0, si = -1, subtool = 0;
    char path[PATH_MAX] = "", cmdname[NAME_MAX + 1] = "";
    size_t pos = 0;

    for (i = 1; i < argc; i++) {
        const char *a = argv[i];
        int m;
        if (!strcmp(a, "-h") || !strcmp(a, "--help")) { usage(stdout); return 0; }
        else if (!strcmp(a, "init") && i == 1) { fputs(init_code, stdout); return 0; }
        else if (!strcmp(a, "--line") && i + 1 < argc) line = argv[++i];
        else if ((m = mode_word(a))) modes |= m;
        else { fprintf(stderr, "fuck: what is '%s'?\n", a); usage(stderr); return 2; }
    }
    if (!line || !*line) { usage(stderr); return 2; }
    if (!modes) modes = M_CMD | M_FLAGS | M_ARGS | M_SUB;

    tokenize(line);
    if (ntok == 0) { fputs("fuck: nothing to fix\n", stderr); return 1; }
    snprintf(cmdname, sizeof cmdname, "%s", tok[0].val);

    /* 1. the program name */
    cmd_ok = (in(builtins, cmdname) || which(cmdname, path)) && !tok[0].dyn;
    if ((modes & M_CMD) && !tok[0].dyn && *tok[0].val) {
        if (ntok > 1 && !strcmp(tok[0].val, tok[1].val) && cmd_ok) { /* git git push */
            tok[1].del = 1;
            say("repeat", tok[1].val, "(removed)");
        } else if (!cmd_ok && !strchr(tok[0].val, '/')) {
            size_t k, n = strlen(tok[0].val);
            char pre[NAME_MAX + 1], pp[PATH_MAX];
            for (k = n - 1; n >= 3 && k >= 2 && !cmd_ok; k--) { /* cd.. -> cd .. */
                if (!strchr("-./~", tok[0].val[k]) || k >= sizeof pre) continue;
                memcpy(pre, tok[0].val, k);
                pre[k] = 0;
                if (in(builtins, pre) || which(pre, pp)) {
                    char *r = xmalloc(n + 2);
                    sprintf(r, "%s %s", pre, tok[0].val + k);
                    say("command", tok[0].val, r);
                    tok[0].rep = r;
                    tok[0].raw = 1;
                    modes &= M_SUDO | M_TRASH; /* the rest of the line was not split into words */
                    cmd_ok = 1;
                }
            }
            if (!cmd_ok) {
                char *c = closest_cmd(tok[0].val);
                if (c) {
                    say("command", tok[0].val, c);
                    tok[0].rep = c;
                    snprintf(cmdname, sizeof cmdname, "%s", c);
                    cmd_ok = which(c, path);
                }
            }
        }
    }

    /* 2. subcommand and flags, from the help of the program */
    if ((modes & (M_SUB | M_FLAGS)) && cmd_ok && !in(builtins, cmdname) && path[0]) {
        int any_flag = 0, need_sub = (modes & M_SUB) && !in(takes_files, cmdname) && first_plain() > 0;
        for (i = 1; i < ntok; i++) if (!tok[i].dyn && tok[i].val[0] == '-' && tok[i].val[1]) any_flag = 1;
        if (need_sub || ((modes & M_FLAGS) && any_flag)) {
            load_help(path, cmdname, NULL);
            subtool = nsub >= 5;
            si = subtool ? first_plain() : -1;
            if (need_sub && subtool && !has(sub, nsub, tok[si].val) && access(tok[si].val, F_OK) != 0) {
                char *c = closest(sub, nsub, tok[si].val, 0);
                if (c) { say("subcommand", tok[si].val, c); tok[si].rep = c; }
            }
            if (modes & M_FLAGS) {
                int end = si > 0 ? si : ntok;
                for (i = 1; i < end && nfl; i++) {
                    if (!strcmp(tok[i].val, "--")) break;
                    if (tok[i].dyn || tok[i].val[0] != '-' || !tok[i].val[1]) continue;
                    fix_flag(&tok[i]);
                    if (tok[i].rep) say("flag", tok[i].val, tok[i].rep);
                }
                if (si > 0 && si + 1 < ntok && (has(sub, nsub, tok[si].rep ? tok[si].rep : tok[si].val))) {
                    int later = 0;
                    for (i = si + 1; i < ntok; i++) if (!tok[i].dyn && tok[i].val[0] == '-' && tok[i].val[1]) later = 1;
                    if (later) {
                        load_help(path, cmdname, tok[si].rep ? tok[si].rep : tok[si].val);
                        for (i = si + 1; i < ntok && nfl; i++) {
                            if (!strcmp(tok[i].val, "--")) break;
                            if (tok[i].dyn || tok[i].val[0] != '-' || !tok[i].val[1]) continue;
                            fix_flag(&tok[i]);
                            if (tok[i].rep) say("flag", tok[i].val, tok[i].rep);
                        }
                    }
                }
            }
        }
    }

    /* 3. paths that do not exist */
    if ((modes & M_ARGS) && in(takes_files, cmdname)) {
        int last = ntok - 1, stop = 0;
        for (i = 1; i < ntok; i++) {
            char *fixed;
            if (!strcmp(tok[i].val, "--")) { stop = 1; continue; }
            if (tok[i].dyn || (!stop && tok[i].val[0] == '-') || !*tok[i].val) continue;
            if (i == last && i > 1 && in(has_dest, cmdname)) continue; /* the target may be new */
            if (tok[i].val[0] != '~' && access(tok[i].val, F_OK) == 0) continue;
            fixed = fix_path(tok[i].val);
            if (fixed) { say("argument", tok[i].val, fixed); tok[i].rep = fixed; }
        }
    }

    /* 4. what the user asked for by name */
    if ((modes & M_TRASH) && !strcmp(cmdname, "rm") && !tok[0].rep) {
        tok[0].rep = xstrdup("trash");
        say("command", "rm", "trash");
        for (i = 1; i < ntok; i++) {
            const char *v = tok[i].val;
            if (v[0] == '-' && v[1] && v[1] != '-' && strspn(v + 1, "rRfivd") == strlen(v + 1)) tok[i].del = 1;
            else if (!strcmp(v, "--recursive") || !strcmp(v, "--force") || !strcmp(v, "--verbose") || !strcmp(v, "--dir")) tok[i].del = 1;
            if (tok[i].del) say("flag", v, "(removed)");
        }
    }
    if ((modes & M_SUDO) && strcmp(cmdname, "sudo")) { sudo = 1; say("added", "sudo", "in front"); }

    /* the line again, with the changed words */
    if (sudo) { fputs("sudo ", stdout); changed = 1; }
    for (i = 0; i < ntok; i++) {
        if (!tok[i].rep && !tok[i].del) continue;
        changed = 1;
        fwrite(line + pos, 1, tok[i].s - pos, stdout);
        if (tok[i].del) { pos = i + 1 < ntok ? tok[i + 1].s : tok[i].e; continue; }
        if (tok[i].raw) fputs(tok[i].rep, stdout);
        else {
            char *q = quote(tok[i].rep);
            fputs(q, stdout);
            free(q);
        }
        pos = tok[i].e;
    }
    if (!changed) { fputs("fuck: nothing to fix\n", stderr); return 1; }
    fputs(line + pos, stdout);
    putchar('\n');
    return 0;
}
