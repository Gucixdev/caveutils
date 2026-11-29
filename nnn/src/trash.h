/*
 * trash.h - freedesktop.org Trash specification 1.0 (https://specifications.freedesktop.org/trash-spec/),
 * built in so trashing does not depend on gio or trash-cli being installed or happy about the mount.
 *
 *   - home trash: $XDG_DATA_HOME/Trash (or ~/.local/share/Trash) for everything on the same device
 *   - other devices: $topdir/.Trash/$uid (when .Trash exists, is a real dir with the sticky bit),
 *     else $topdir/.Trash-$uid, created 0700; "Path=" is then relative to $topdir
 *   - files/NAME and info/NAME.trashinfo; a collision picks NAME.2, NAME.3, ... (the .trashinfo is
 *     created with O_EXCL, so two trashers never take the same name)
 *   - when the topdir has no usable trash the item goes to the home trash by copying; the original is
 *     removed only after the whole copy succeeded, and a failed copy is cleaned up and the original
 *     is left untouched: nothing is lost on any error
 *
 * Plain libc only, one function for callers: nt_trash(). Included by nnn.c and by tests/trash_test.c.
 * NNN_TRASH_HOME_ONLY=1 skips the per-mount trash (used by the tests to reach the copy fallback).
 */
#ifndef NNN_TRASH_H
#define NNN_TRASH_H

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#if defined(__GNUC__)
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wformat-truncation" /* every snprintf here is checked or may truncate by design */
#endif

#define NT_NAME_KEEP 200 /* longest base name kept: ".trashinfo" and ".NNN" still fit in NAME_MAX */

static int nt_err(char *msg, size_t cap, const char *what, const char *name, int err)
{
	if (msg && cap)
		snprintf(msg, cap, "trash: %s%s%s%s%s", name ? name : "", name ? ": " : "", what,
			 err ? ": " : "", err ? strerror(err) : "");
	return -1;
}

/* mkdir -p with a mode for the last component(s) */
static int nt_mkdir_p(const char *path, mode_t mode)
{
	char buf[PATH_MAX];
	char *p;

	if (strlen(path) >= sizeof(buf))
		return ENAMETOOLONG;
	strcpy(buf, path);
	for (p = buf + 1; *p; ++p) {
		if (*p == '/') {
			*p = '\0';
			if (mkdir(buf, mode) == -1 && errno != EEXIST)
				return errno;
			*p = '/';
		}
	}
	if (mkdir(buf, mode) == -1 && errno != EEXIST)
		return errno;
	return 0;
}

/* RFC 3986 percent-encoding as the spec wants it for Path=: everything but unreserved characters and / */
static int nt_encode(const char *src, char *dst, size_t cap)
{
	static const char hex[] = "0123456789ABCDEF";
	size_t n = 0;

	for (; *src; ++src) {
		unsigned char c = (unsigned char)*src;

		if ((c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z') || (c >= '0' && c <= '9')
		    || c == '-' || c == '_' || c == '.' || c == '~' || c == '/') {
			if (n + 1 >= cap)
				return -1;
			dst[n++] = (char)c;
		} else {
			if (n + 3 >= cap)
				return -1;
			dst[n++] = '%';
			dst[n++] = hex[c >> 4];
			dst[n++] = hex[c & 15];
		}
	}
	dst[n] = '\0';
	return 0;
}

static int nt_join(char *out, size_t cap, const char *a, const char *b)
{
	int n = snprintf(out, cap, "%s/%s", a, b);

	return (n < 0 || (size_t)n >= cap) ? -1 : 0;
}

/* ---- removing and copying trees (lstat everywhere: a symlink is never followed) ---- */

/* Removes path and everything below it. Stays on dev (0: the device of path itself). */
static int nt_rm_tree(const char *path, dev_t dev)
{
	struct stat sb;

	if (lstat(path, &sb) == -1)
		return errno == ENOENT ? 0 : -1;
	if (!S_ISDIR(sb.st_mode))
		return unlink(path);
	if (!dev)
		dev = sb.st_dev;
	if (sb.st_dev != dev)
		return 0; /* a mount point below: not ours to empty */
	if ((sb.st_mode & 0700) != 0700)
		(void)chmod(path, (sb.st_mode & 07777) | 0700);

	DIR *d = opendir(path);
	struct dirent *e;
	int rc = 0;

	if (!d)
		return -1;
	while ((e = readdir(d))) {
		char child[PATH_MAX];

		if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, ".."))
			continue;
		if (nt_join(child, sizeof(child), path, e->d_name) == -1 || nt_rm_tree(child, dev) == -1)
			rc = -1;
	}
	closedir(d);
	if (rc == 0 && rmdir(path) == -1)
		rc = -1;
	return rc;
}

static int nt_copy_file(const char *src, const char *dst, const struct stat *sb)
{
	char buf[65536];
	int in = open(src, O_RDONLY | O_NOCTTY | O_NONBLOCK), out, err = 0;
	ssize_t n;

	if (in == -1)
		return -1;
	out = open(dst, O_WRONLY | O_CREAT | O_EXCL, 0600);
	if (out == -1) {
		err = errno;
		close(in);
		errno = err;
		return -1;
	}
	while ((n = read(in, buf, sizeof(buf))) > 0) {
		char *p = buf;

		while (n > 0) {
			ssize_t w = write(out, p, (size_t)n);

			if (w < 0) {
				if (errno == EINTR)
					continue;
				err = errno;
				goto fail;
			}
			p += w;
			n -= w;
		}
	}
	if (n < 0) {
		err = errno;
		goto fail;
	}
	(void)fchmod(out, sb->st_mode & 07777);
	if (close(out) == -1) {
		err = errno;
		close(in);
		errno = err;
		return -1;
	}
	close(in);
	return 0;
fail:
	close(in);
	close(out);
	errno = err;
	return -1;
}

static void nt_copy_times(const char *dst, const struct stat *sb)
{
	struct timespec ts[2];

	ts[0] = sb->st_atim;
	ts[1] = sb->st_mtim;
	(void)utimensat(AT_FDCWD, dst, ts, AT_SYMLINK_NOFOLLOW);
}

/* Copies src (file, symlink as a link, fifo, directory with content) to dst, which must not exist */
static int nt_copy_tree(const char *src, const char *dst)
{
	struct stat sb;

	if (lstat(src, &sb) == -1)
		return -1;
	if (S_ISLNK(sb.st_mode)) {
		char target[PATH_MAX];
		ssize_t n = readlink(src, target, sizeof(target) - 1);

		if (n < 0)
			return -1;
		target[n] = '\0';
		if (symlink(target, dst) == -1)
			return -1;
	} else if (S_ISREG(sb.st_mode)) {
		if (nt_copy_file(src, dst, &sb) == -1)
			return -1;
	} else if (S_ISFIFO(sb.st_mode)) {
		if (mkfifo(dst, sb.st_mode & 0777) == -1)
			return -1;
	} else if (S_ISDIR(sb.st_mode)) {
		DIR *d;
		struct dirent *e;
		int rc = 0, err = 0;

		if (mkdir(dst, 0700) == -1)
			return -1;
		d = opendir(src); /* an unreadable directory fails here and the whole copy is undone */
		if (!d)
			return -1;
		while (rc == 0 && (e = readdir(d))) {
			char cs[PATH_MAX], cd[PATH_MAX];

			if (!strcmp(e->d_name, ".") || !strcmp(e->d_name, ".."))
				continue;
			if (nt_join(cs, sizeof(cs), src, e->d_name) == -1 || nt_join(cd, sizeof(cd), dst, e->d_name) == -1) {
				errno = ENAMETOOLONG;
				rc = -1;
			} else if (nt_copy_tree(cs, cd) == -1)
				rc = -1;
			if (rc == -1)
				err = errno;
		}
		closedir(d);
		if (rc == -1) {
			errno = err;
			return -1;
		}
		(void)chmod(dst, sb.st_mode & 07777);
	} else {
		errno = ENOTSUP; /* socket, device node: nothing sensible to copy */
		return -1;
	}
	nt_copy_times(dst, &sb);
	return 0;
}

/* ---- which trash directory ---- */

/* Directory for the per-mount trash of topdir, created if needed; 0 on success */
static int nt_topdir_trash(const char *top, char *out, size_t cap)
{
	struct stat sb;
	char shared[PATH_MAX], uid[24];
	uid_t u = getuid();

	snprintf(uid, sizeof(uid), "%lu", (unsigned long)u);
	/* 1) $topdir/.Trash/$uid: only when .Trash is a real directory (not a symlink) with the sticky bit */
	if (nt_join(shared, sizeof(shared), top, ".Trash") == 0 && lstat(shared, &sb) == 0
	    && S_ISDIR(sb.st_mode) && (sb.st_mode & S_ISVTX)) {
		if (nt_join(out, cap, shared, uid) == 0 && (mkdir(out, 0700) == 0 || errno == EEXIST)
		    && lstat(out, &sb) == 0 && S_ISDIR(sb.st_mode) && sb.st_uid == u)
			return 0;
	}
	/* 2) $topdir/.Trash-$uid */
	snprintf(shared, sizeof(shared), "%s/.Trash-%s", top, uid);
	if (mkdir(shared, 0700) == -1 && errno != EEXIST)
		return -1;
	if (lstat(shared, &sb) == -1 || !S_ISDIR(sb.st_mode) || sb.st_uid != u)
		return -1;
	if (strlen(shared) >= cap)
		return -1;
	strcpy(out, shared);
	return 0;
}

/* The mount point that contains dir (dir is absolute and resolved) */
static void nt_topdir(const char *dir, char *top, size_t cap)
{
	struct stat sb, up;
	char cur[PATH_MAX];
	char *slash;

	snprintf(cur, sizeof(cur), "%s", dir);
	if (stat(cur, &sb) == -1) {
		snprintf(top, cap, "/");
		return;
	}
	while (strcmp(cur, "/")) {
		char parent[PATH_MAX];

		snprintf(parent, sizeof(parent), "%s", cur);
		slash = strrchr(parent, '/');
		if (slash == parent)
			parent[1] = '\0';
		else
			*slash = '\0';
		if (stat(parent, &up) == -1 || up.st_dev != sb.st_dev)
			break;
		snprintf(cur, sizeof(cur), "%s", parent);
	}
	snprintf(top, cap, "%s", cur);
}

/* Takes a free name in trash/info (O_EXCL) and the matching one in trash/files; writes the .trashinfo */
static int nt_reserve(const char *trash, const char *base, const char *pathfield, char *infop, char *filep,
		      size_t cap)
{
	char name[NAME_MAX + 1], enc[PATH_MAX * 3], body[PATH_MAX * 3 + 80];
	char dir[PATH_MAX];
	struct tm t;
	time_t now = time(NULL);
	struct stat sb;
	int n, fd;

	snprintf(name, sizeof(name), "%.*s", NT_NAME_KEEP, base);
	if (nt_encode(pathfield, enc, sizeof(enc)) == -1) {
		errno = ENAMETOOLONG;
		return -1;
	}
	localtime_r(&now, &t);
	snprintf(body, sizeof(body), "[Trash Info]\nPath=%s\nDeletionDate=%04d-%02d-%02dT%02d:%02d:%02d\n", enc,
		 t.tm_year + 1900, t.tm_mon + 1, t.tm_mday, t.tm_hour, t.tm_min, t.tm_sec);
	for (n = 1; n < 100000; ++n) {
		char cand[NAME_MAX + 1];

		if (n == 1)
			snprintf(cand, sizeof(cand), "%s", name);
		else
			snprintf(cand, sizeof(cand), "%s.%d", name, n);
		snprintf(dir, sizeof(dir), "%s/info", trash);
		if (snprintf(infop, cap, "%s/%s.trashinfo", dir, cand) >= (int)cap
		    || snprintf(filep, cap, "%s/files/%s", trash, cand) >= (int)cap) {
			errno = ENAMETOOLONG;
			return -1;
		}
		if (lstat(filep, &sb) == 0 || errno != ENOENT)
			continue; /* a leftover without .trashinfo is still not ours to overwrite */
		fd = open(infop, O_WRONLY | O_CREAT | O_EXCL, 0600);
		if (fd == -1) {
			if (errno == EEXIST)
				continue;
			return -1;
		}
		if (write(fd, body, strlen(body)) != (ssize_t)strlen(body)) {
			int e = errno ? errno : EIO;

			close(fd);
			unlink(infop);
			errno = e;
			return -1;
		}
		if (close(fd) == -1) {
			int e = errno;

			unlink(infop);
			errno = e;
			return -1;
		}
		return 0;
	}
	errno = EEXIST;
	return -1;
}

/*
 * Move path to the trash. 0 on success; -1 with a one-line message in msg (for the status line) on failure.
 * The item is either in the trash with its .trashinfo, or exactly where it was.
 */
static int nt_trash(const char *path, char *msg, size_t cap)
{
	struct stat sb, hb, pb;
	char abs[PATH_MAX], dir[PATH_MAX], rdir[PATH_MAX], datahome[PATH_MAX], home_trash[PATH_MAX];
	char top[PATH_MAX], trash[PATH_MAX], infop[PATH_MAX], filep[PATH_MAX], pathfield[PATH_MAX];
	const char *base, *xdg, *home, *label = path; /* label: the name in messages */
	char *slash;
	int viatop = 0, e;

	if (!path || !*path)
		return nt_err(msg, cap, "empty name", NULL, 0);
	if (strrchr(path, '/') && strrchr(path, '/')[1])
		label = strrchr(path, '/') + 1;
	if (lstat(path, &sb) == -1)
		return nt_err(msg, cap, "cannot stat", label, errno);

	/* absolute path with the directory resolved (symlinked parents) and the entry itself left alone */
	if (path[0] == '/')
		snprintf(abs, sizeof(abs), "%s", path);
	else {
		char cwd[PATH_MAX];

		if (!getcwd(cwd, sizeof(cwd)))
			return nt_err(msg, cap, "cannot get the current directory", label, errno);
		if (nt_join(abs, sizeof(abs), cwd, path) == -1)
			return nt_err(msg, cap, "path too long", label, 0);
	}
	{
		size_t n = strlen(abs);

		while (n > 1 && abs[n - 1] == '/')
			abs[--n] = '\0';
	}
	slash = strrchr(abs, '/');
	if (!slash || !slash[1] || !strcmp(slash + 1, ".") || !strcmp(slash + 1, ".."))
		return nt_err(msg, cap, "refusing to trash this path", label, 0);
	base = slash + 1;
	if (slash == abs)
		snprintf(dir, sizeof(dir), "/");
	else {
		*slash = '\0';
		snprintf(dir, sizeof(dir), "%s", abs);
		*slash = '/';
	}
	if (!realpath(dir, rdir))
		return nt_err(msg, cap, "cannot resolve the directory", label, errno);

	/* home trash */
	xdg = getenv("XDG_DATA_HOME");
	home = getenv("HOME");
	if (xdg && xdg[0] == '/')
		snprintf(datahome, sizeof(datahome), "%s", xdg);
	else if (home && home[0] == '/')
		snprintf(datahome, sizeof(datahome), "%s/.local/share", home);
	else
		return nt_err(msg, cap, "no HOME or XDG_DATA_HOME", label, 0);
	if ((e = nt_mkdir_p(datahome, 0700)))
		return nt_err(msg, cap, "cannot create the data directory", datahome, e);
	if (nt_join(home_trash, sizeof(home_trash), datahome, "Trash") == -1)
		return nt_err(msg, cap, "path too long", label, 0);
	if (stat(datahome, &hb) == -1 || stat(rdir, &pb) == -1)
		return nt_err(msg, cap, "cannot stat", label, errno);

	/* never trash a trash directory or something inside the one in use */
	{
		size_t hl = strlen(home_trash);

		if (!strncmp(abs, home_trash, hl) && (abs[hl] == '\0' || abs[hl] == '/'))
			return nt_err(msg, cap, "this is already in the trash", label, 0);
	}

	snprintf(trash, sizeof(trash), "%s", home_trash);
	snprintf(pathfield, sizeof(pathfield), "%s/%s", strcmp(rdir, "/") ? rdir : "", base);
	if (pb.st_dev != hb.st_dev) {
		const char *only = getenv("NNN_TRASH_HOME_ONLY");

		nt_topdir(rdir, top, sizeof(top));
		if (!(only && only[0] == '1') && nt_topdir_trash(top, trash, sizeof(trash)) == 0) {
			size_t tl = strlen(top);
			const char *rel = pathfield + (tl > 1 ? tl : 0);

			viatop = 1;
			snprintf(pathfield, sizeof(pathfield), "%s", *rel == '/' ? rel + 1 : rel);
		} else
			snprintf(trash, sizeof(trash), "%s", home_trash); /* copy into the home trash instead */
	}
	{
		char sub[PATH_MAX];

		if (nt_join(sub, sizeof(sub), trash, "files") == -1 || (e = nt_mkdir_p(sub, 0700)))
			return nt_err(msg, cap, "cannot create the trash directory", trash, e);
		if (nt_join(sub, sizeof(sub), trash, "info") == -1 || (e = nt_mkdir_p(sub, 0700)))
			return nt_err(msg, cap, "cannot create the trash directory", trash, e);
	}

	if (nt_reserve(trash, base, pathfield, infop, filep, sizeof(infop)) == -1)
		return nt_err(msg, cap, "cannot create the trash entry", label, errno);

	/* the original may have changed while we picked the name: take the same path again */
	{
		char src[PATH_MAX];

		if (nt_join(src, sizeof(src), rdir, base) == -1) {
			unlink(infop);
			return nt_err(msg, cap, "path too long", label, 0);
		}
		if (rename(src, filep) == 0)
			return 0;
		e = errno;
		if (e != EXDEV || viatop) {
			unlink(infop);
			return nt_err(msg, cap, "cannot move to the trash", label, e);
		}
		/* other device and no trash there: copy first, remove the original only when the copy is whole */
		if (nt_copy_tree(src, filep) == -1) {
			e = errno;
			(void)nt_rm_tree(filep, 0);
			unlink(infop);
			return nt_err(msg, cap, "copy to the trash failed, the original is untouched", label, e);
		}
		if (nt_rm_tree(src, sb.st_dev) == -1) {
			e = errno;
			return nt_err(msg, cap, "copied to the trash, but the original could not be removed", label, e);
		}
	}
	return 0;
}

#if defined(__GNUC__)
#pragma GCC diagnostic pop
#endif

#endif /* NNN_TRASH_H */
