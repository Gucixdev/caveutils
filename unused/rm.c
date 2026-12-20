/* rm - rm(1) that shows a progress bar and the time left while it deletes a big tree.
 *
 * It does the deleting itself only for -r in a terminal (stderr is a tty) with nothing but -r -R -f -d, --recursive,
 * --force, --dir, --one-file-system, --preserve-root and --. Everything else runs /usr/bin/rm with the same arguments:
 * scripts and pipes, -i -I -v and any other option, "." ".." "/" and "link/" operands, and -r without -f when something
 * in the tree is write protected (so GNU rm asks its questions). Nothing has been deleted at the point of that switch.
 *
 * First pass counts entries and bytes, second pass deletes. The estimate weighs one entry as one unit plus one unit per
 * MiB it frees, and mixes the average speed so far with the speed of the last few seconds.
 *
 * Symlinks are never followed: the walk uses openat(O_NOFOLLOW) and unlinkat().
 * CAVE_RM_PROGRESS=1 takes this path without a terminal and draws at once (for the tests).
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdarg.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/resource.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define REAL_RM "/usr/bin/rm"
#define MIB (1024.0 * 1024.0)

static int force, onefs, forced_progress;
static int failed, shown;
static int write_protected, unreadable;
static uint64_t total_n, total_b, done_n, done_b;
static double started, last_draw, last_work, recent_rate, first_draw_after = 0.3;
static volatile sig_atomic_t interrupted;

static char *path;
static size_t path_len, path_cap;

static void real_rm(char **argv)
{
	execv(REAL_RM, argv);
	fprintf(stderr, "rm: cannot run %s: %s\n", REAL_RM, strerror(errno));
	exit(1);
}

static double now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (double)t.tv_sec + (double)t.tv_nsec / 1e9;
}

static size_t path_push(const char *name)
{
	size_t old = path_len, n = strlen(name);
	if (path_len + n + 2 > path_cap) {
		path_cap = (path_len + n + 2) * 2;
		path = realloc(path, path_cap);
		if (!path) { fputs("rm: out of memory\n", stderr); exit(1); }
	}
	if (path_len && path[path_len - 1] != '/') path[path_len++] = '/';
	memcpy(path + path_len, name, n + 1);
	path_len += n;
	return old;
}

static void path_pop(size_t old) { path_len = old; path[old] = 0; }

static void clear_line(void) { if (shown) fputs("\r\033[K", stderr); }

/* a file name must not reach the terminal as control codes */
static void report(const char *what, int err)
{
	clear_line();
	fprintf(stderr, "rm: %s '", what);
	for (const unsigned char *p = (const unsigned char *)path; *p; p++) fputc(*p < 32 || *p == 127 ? '?' : *p, stderr);
	fprintf(stderr, "': %s\n", strerror(err));
	failed++;
	last_draw = 0;
}

static void human(char *out, size_t cap, uint64_t b)
{
	static const char *unit[] = { "B", "KiB", "MiB", "GiB", "TiB", "PiB" };
	double v = (double)b;
	int u = 0;
	while (v >= 1024 && u < 5) { v /= 1024; u++; }
	snprintf(out, cap, u ? "%.1f %s" : "%.0f %s", v, unit[u]);
}

static void clock_text(char *out, size_t cap, double s)
{
	long t = (long)(s + 0.5);
	if (t >= 3600) snprintf(out, cap, "%ld:%02ld:%02ld", t / 3600, t / 60 % 60, t % 60);
	else snprintf(out, cap, "%ld:%02ld", t / 60, t % 60);
}

static double work(uint64_t n, uint64_t b) { return (double)n + (double)b / MIB; }

static void draw(void)
{
	double t = now();
	if (t - started < first_draw_after || t - last_draw < 0.1) return;

	double done = work(done_n, done_b), all = work(total_n, total_b), dt = t - (last_draw ? last_draw : started);
	if (dt > 0) {
		double rate = (done - last_work) / dt;
		recent_rate = recent_rate > 0 ? recent_rate + (rate - recent_rate) * dt / (dt + 3.0) : rate;
	}
	last_work = done;
	last_draw = t;

	double part = all > 0 ? done / all : 1;
	if (part > 1) part = 1;
	double speed = (done / (t - started) + recent_rate) / 2;
	char el[24], left[24] = "?", got[24], of[24], text[200], bar[41];
	clock_text(el, sizeof el, t - started);
	if (speed > 0 && t - started >= 1.0) clock_text(left, sizeof left, all > done ? (all - done) / speed : 0);
	human(got, sizeof got, done_b);
	human(of, sizeof of, total_b);
	snprintf(text, sizeof text, "%3.0f%%  %llu/%llu  %s/%s  %s, ~%s left", part * 100,
		 (unsigned long long)done_n, (unsigned long long)total_n, got, of, el, left);

	struct winsize ws;
	int cols = ioctl(2, TIOCGWINSZ, &ws) == 0 && ws.ws_col ? ws.ws_col : 80;
	int room = cols - 1 - (int)strlen(text) - 3;
	if (room > 40) room = 40;
	if (room >= 8) {
		for (int i = 0; i < room; i++) bar[i] = i < (int)(part * room) ? '#' : '-';
		bar[room] = 0;
		fprintf(stderr, "\r\033[K[%s] %s", bar, text);
	} else {
		fprintf(stderr, "\r\033[K%.*s", cols - 1, text);
	}
	fflush(stderr);
	shown = 1;
}

static void counting(void)
{
	double t = now();
	if (t - started < first_draw_after || t - last_draw < 0.1) return;
	last_draw = t;
	fprintf(stderr, "\r\033[Krm: counting %llu", (unsigned long long)total_n);
	fflush(stderr);
	shown = 1;
}

/* bytes a removal gives back: nothing while other hard links remain */
static uint64_t frees(const struct stat *st)
{
	return S_ISDIR(st->st_mode) || st->st_nlink > 1 ? 0 : (uint64_t)st->st_blocks * 512;
}

static DIR *open_dir(int at, const char *name, const struct stat *want)
{
	int fd = openat(at, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
	if (fd < 0) return NULL;
	struct stat st;
	DIR *d = NULL;
	if (fstat(fd, &st) == 0 && st.st_dev == want->st_dev && st.st_ino == want->st_ino) d = fdopendir(fd);
	else errno = ESTALE; /* swapped for another directory since we looked */
	if (!d) { int e = errno; close(fd); errno = e; }
	return d;
}

static int dots(const char *n) { return n[0] == '.' && (!n[1] || (n[1] == '.' && !n[2])); }

static void count(int at, const char *name, dev_t dev)
{
	struct stat st;
	if (interrupted || fstatat(at, name, &st, AT_SYMLINK_NOFOLLOW) != 0) return;
	if (!force && !S_ISLNK(st.st_mode) && faccessat(at, name, W_OK, AT_EACCESS) != 0) write_protected = 1;
	total_n++;
	total_b += frees(&st);
	counting();
	if (!S_ISDIR(st.st_mode) || (onefs && st.st_dev != dev)) return;
	DIR *d = open_dir(at, name, &st);
	if (!d) { unreadable = 1; return; }
	for (struct dirent *e; (e = readdir(d));)
		if (!dots(e->d_name)) count(dirfd(d), e->d_name, dev);
	closedir(d);
}

static void gone(uint64_t bytes)
{
	done_n++;
	done_b += bytes;
	draw();
}

static void wipe(int at, const char *name, dev_t dev)
{
	struct stat st;
	if (interrupted) return;
	if (fstatat(at, name, &st, AT_SYMLINK_NOFOLLOW) != 0) {
		if (!(force && errno == ENOENT)) report("cannot remove", errno);
		return;
	}
	if (!S_ISDIR(st.st_mode)) {
		if (unlinkat(at, name, 0) == 0) gone(frees(&st));
		else if (!(force && errno == ENOENT)) report("cannot remove", errno);
		return;
	}
	if (onefs && st.st_dev != dev) { report("skipping, on a different device", EXDEV); return; }

	DIR *d = open_dir(at, name, &st);
	if (!d) {
		int why = errno;
		if (unlinkat(at, name, AT_REMOVEDIR) == 0) gone(0); /* an empty directory we may not read */
		else report("cannot remove", why);
		return;
	}
	int errors_before = failed;
	for (;;) {
		uint64_t before = done_n;
		for (struct dirent *e; !interrupted && (e = readdir(d));) {
			if (dots(e->d_name)) continue;
			size_t old = path_push(e->d_name);
			wipe(dirfd(d), e->d_name, dev);
			path_pop(old);
		}
		if (interrupted) break;
		if (unlinkat(at, name, AT_REMOVEDIR) == 0) { gone(0); break; }
		int why = errno;
		/* some filesystems skip entries when a directory shrinks while it is read: go round again */
		if (why == ENOTEMPTY && done_n != before && failed == errors_before) { rewinddir(d); continue; }
		/* when a child already failed, its message is the useful one */
		if (failed == errors_before && !(force && why == ENOENT)) report("cannot remove", why);
		break;
	}
	closedir(d);
}

static void on_int(int sig) { (void)sig; interrupted = 1; }

/* operands GNU rm has its own rules and messages for */
static int special(const char *p)
{
	size_t n = strlen(p), end = n;
	struct stat st, root;
	if (!n) return 1;
	while (end > 1 && p[end - 1] == '/') end--;
	size_t from = end;
	while (from > 0 && p[from - 1] != '/') from--;
	if ((end - from == 1 && p[from] == '.') || (end - from == 2 && p[from] == '.' && p[from + 1] == '.')) return 1;
	if (lstat(p, &st) == 0 && lstat("/", &root) == 0 && st.st_dev == root.st_dev && st.st_ino == root.st_ino) return 1;
	if (end != n) { /* trailing slash */
		char *bare = strndup(p, end);
		int link = !bare || (lstat(bare, &st) == 0 && S_ISLNK(st.st_mode));
		free(bare);
		return link;
	}
	return 0;
}

int main(int argc, char **argv)
{
	const char *env = getenv("CAVE_RM_PROGRESS");
	forced_progress = env && !strcmp(env, "1");
	if (!forced_progress && !isatty(2)) real_rm(argv);

	int recursive = 0, options = 1, nop = 0;
	char **operand = calloc((size_t)argc, sizeof *operand);
	if (!operand) real_rm(argv);
	for (int i = 1; i < argc; i++) {
		const char *a = argv[i];
		if (!options || a[0] != '-' || !a[1]) {
			if (special(a)) real_rm(argv);
			operand[nop++] = argv[i];
		} else if (!strcmp(a, "--")) options = 0;
		else if (!strcmp(a, "--recursive")) recursive = 1;
		else if (!strcmp(a, "--force")) force = 1;
		else if (!strcmp(a, "--one-file-system")) onefs = 1;
		else if (!strcmp(a, "--dir") || !strcmp(a, "--preserve-root")) continue;
		else if (a[1] == '-') real_rm(argv);
		else for (const char *c = a + 1; *c; c++) {
			if (*c == 'r' || *c == 'R') recursive = 1;
			else if (*c == 'f') force = 1;
			else if (*c != 'd') real_rm(argv);
		}
	}
	if (!recursive || !nop) real_rm(argv);

	/* one descriptor per level of depth */
	struct rlimit lim;
	if (getrlimit(RLIMIT_NOFILE, &lim) == 0 && lim.rlim_cur < lim.rlim_max) {
		lim.rlim_cur = lim.rlim_max;
		setrlimit(RLIMIT_NOFILE, &lim);
	}
	if (forced_progress) first_draw_after = 0;

	started = now();
	for (int i = 0; i < nop; i++) {
		struct stat st;
		if (lstat(operand[i], &st) == 0) count(AT_FDCWD, operand[i], st.st_dev);
	}
	clear_line();
	if (!force && (write_protected || unreadable)) real_rm(argv);

	struct sigaction sa = { .sa_handler = on_int };
	sigaction(SIGINT, &sa, NULL);

	started = now();
	last_draw = last_work = 0;
	for (int i = 0; i < nop && !interrupted; i++) {
		struct stat st;
		path_len = 0;
		path_push(operand[i]);
		dev_t dev = lstat(operand[i], &st) == 0 ? st.st_dev : 0;
		wipe(AT_FDCWD, operand[i], dev);
	}

	if (shown) {
		char took[24], size[24];
		clock_text(took, sizeof took, now() - started);
		human(size, sizeof size, done_b);
		fprintf(stderr, "\r\033[Krm: %s %llu of %llu, %s in %s%s\n", interrupted ? "interrupted, removed" : "removed",
			(unsigned long long)done_n, (unsigned long long)total_n, size, took, failed ? ", with errors" : "");
	}
	if (interrupted) {
		signal(SIGINT, SIG_DFL);
		raise(SIGINT);
	}
	free(operand);
	free(path);
	return failed ? 1 : 0;
}
