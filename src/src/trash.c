/* trash - move files to the freedesktop.org Trash instead of deleting them.
 *
 *   trash [--] FILE...
 *
 * Writes the Trash spec directly: the file goes to Trash/files/ and a
 * Trash/info/NAME.trashinfo records where it came from, so a file manager
 * can restore it. Needs no trash-cli. A name that is already taken becomes
 * NAME.2, NAME.3, ... Exit 1 when any FILE could not be trashed. */

#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

extern char **environ;

static char files_dir[PATH_MAX];
static char info_dir[PATH_MAX];

static void usage(FILE *f)
{
    fputs("usage: trash [--] FILE...\n"
          "Move each FILE to the freedesktop.org Trash (restorable from a file manager).\n"
          "Exit 1 when any FILE could not be trashed.\n", f);
}

static int mkpath(const char *path)
{
    char buf[PATH_MAX];
    size_t n = strlen(path), i;

    if (n >= sizeof buf) { errno = ENAMETOOLONG; return -1; }
    memcpy(buf, path, n + 1);
    for (i = 1; i < n; i++) {
        if (buf[i] != '/') continue;
        buf[i] = 0;
        if (mkdir(buf, 0700) < 0 && errno != EEXIST) return -1;
        buf[i] = '/';
    }
    if (mkdir(buf, 0700) < 0 && errno != EEXIST) return -1;
    return 0;
}

/* The spec wants Path= percent-encoded: a newline or % in a name must not
 * break the file. Unreserved characters and '/' stay as they are. */
static void encode(const char *s, char *out)
{
    static const char hex[] = "0123456789ABCDEF";
    for (; *s; s++) {
        unsigned char c = (unsigned char)*s;
        if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9') ||
            c == '.' || c == '_' || c == '~' || c == '/' || c == '-')
            *out++ = (char)c;
        else {
            *out++ = '%';
            *out++ = hex[c >> 4];
            *out++ = hex[c & 15];
        }
    }
    *out = 0;
}

/* Absolute path of P without following P itself if it is a symlink:
 * the directory part is resolved, the last name is kept. */
static int absolute(const char *p, const char *base, char *out)
{
    char dir[PATH_MAX], real[PATH_MAX];
    size_t dl = (size_t)(base - p);

    if (dl == 0) strcpy(dir, ".");
    else if (dl >= sizeof dir) { errno = ENAMETOOLONG; return -1; }
    else { memcpy(dir, p, dl); dir[dl] = 0; }
    if (!realpath(dir, real)) return -1;
    if (snprintf(out, PATH_MAX, "%s%s%s", real, strcmp(real, "/") ? "/" : "", base) >= PATH_MAX) {
        errno = ENAMETOOLONG;
        return -1;
    }
    return 0;
}

/* rename() cannot cross a filesystem; mv(1) can. */
static int move_across(const char *from, const char *to)
{
    char *argv[] = { "mv", "--", (char *)from, (char *)to, NULL };
    pid_t pid;
    int st;

    if (posix_spawnp(&pid, "mv", NULL, NULL, argv, environ) != 0) return -1;
    if (waitpid(pid, &st, 0) < 0) return -1;
    return WIFEXITED(st) && WEXITSTATUS(st) == 0 ? 0 : -1;
}

static int trash_one(const char *arg)
{
    char p[PATH_MAX], abs[PATH_MAX], enc[3 * PATH_MAX + 1];
    char name[PATH_MAX], info[2 * PATH_MAX + 16], dest[2 * PATH_MAX + 16];
    struct stat sb;
    const char *base;
    size_t n = strlen(arg);
    int fd = -1, i;
    time_t now;
    struct tm tm;
    char when[32];

    if (n >= sizeof p) { fprintf(stderr, "trash: name too long: %.60s...\n", arg); return 1; }
    memcpy(p, arg, n + 1);
    while (n > 1 && p[n - 1] == '/') p[--n] = 0; /* "dir/" is "dir" */
    if (lstat(p, &sb) < 0) { fprintf(stderr, "trash: no such file: %s\n", arg); return 1; }
    base = strrchr(p, '/');
    base = base ? base + 1 : p;
    if (!*base || !strcmp(base, ".") || !strcmp(base, "..")) {
        fprintf(stderr, "trash: not trashing %s\n", arg);
        return 1;
    }
    if (absolute(p, base, abs) < 0) { fprintf(stderr, "trash: %s: %s\n", arg, strerror(errno)); return 1; }
    encode(abs, enc);

    /* the .trashinfo is created O_EXCL, so two trash runs never take one name */
    for (i = 1;; i++) {
        struct stat t;
        if (i == 1) snprintf(name, sizeof name, "%s", base);
        else snprintf(name, sizeof name, "%.*s.%d", NAME_MAX - 12, base, i); /* room for ".trashinfo" */
        snprintf(dest, sizeof dest, "%s/%s", files_dir, name);
        if (lstat(dest, &t) == 0) continue;
        snprintf(info, sizeof info, "%s/%s.trashinfo", info_dir, name);
        fd = open(info, O_WRONLY | O_CREAT | O_EXCL, 0600);
        if (fd >= 0) break;
        if (errno != EEXIST) { fprintf(stderr, "trash: cannot write %s: %s\n", info, strerror(errno)); return 1; }
    }

    now = time(NULL);
    localtime_r(&now, &tm);
    strftime(when, sizeof when, "%Y-%m-%dT%H:%M:%S", &tm);
    if (dprintf(fd, "[Trash Info]\nPath=%s\nDeletionDate=%s\n", enc, when) < 0 || close(fd) < 0) {
        fprintf(stderr, "trash: cannot write %s: %s\n", info, strerror(errno));
        unlink(info);
        return 1;
    }

    if (rename(p, dest) < 0 && !(errno == EXDEV && move_across(p, dest) == 0)) {
        fprintf(stderr, "trash: could not trash %s: %s\n", arg, strerror(errno));
        unlink(info);
        return 1;
    }
    printf("trashed: %s\n", arg);
    return 0;
}

int main(int argc, char **argv)
{
    const char *xdg = getenv("XDG_DATA_HOME"), *home = getenv("HOME");
    char root[PATH_MAX - 8];
    int i = 1, rc = 0;

    if (i < argc && (!strcmp(argv[i], "-h") || !strcmp(argv[i], "--help"))) { usage(stdout); return 0; }
    if (i < argc && !strcmp(argv[i], "--")) i++;
    if (i >= argc) { usage(stderr); return 1; }

    if (xdg && *xdg) snprintf(root, sizeof root, "%s/Trash", xdg);
    else if (home && *home) snprintf(root, sizeof root, "%s/.local/share/Trash", home);
    else { fputs("trash: neither XDG_DATA_HOME nor HOME is set\n", stderr); return 1; }
    snprintf(files_dir, sizeof files_dir, "%s/files", root);
    snprintf(info_dir, sizeof info_dir, "%s/info", root);
    if (mkpath(files_dir) < 0 || mkpath(info_dir) < 0) {
        fprintf(stderr, "trash: cannot create %s: %s\n", root, strerror(errno));
        return 1;
    }

    for (; i < argc; i++) rc |= trash_one(argv[i]);
    return rc;
}
