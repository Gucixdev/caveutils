/* keys.c - see keys.h. */
#define _GNU_SOURCE
#include "keys.h"
#include "licence.h"
#include "netlink_priv.h"

#include <dirent.h>
#include <errno.h>
#include <pwd.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

const char *netman_keys_ssh_dir = "~/.ssh";
int netman_keys_warn_days = 30;

void netman_keys_state(netman_kexp *k)
{
	time_t now = netman_lic_now();
	if (!k->expires) { k->days = 99999; if (k->state != 3) k->state = 0; return; }
	if (now >= k->expires) { k->days = (int)(-((now - k->expires) / 86400) - 1); k->state = 2; return; }
	k->days = (int)((k->expires - now) / 86400);
	if (k->state != 3) k->state = k->days < netman_keys_warn_days ? 1 : 0;
}

/* ---- gpg: `sec:u:255:22:KEYID:created:expires:::u:::scESC:::+:::ed25519:::0:` (fields counted from 1) ---- */
static int gpg__split(char *line, char *f[], int max)
{
	int n = 0;
	for (;;) {
		char *c;
		if (n < max) f[n] = line;
		n++;
		if (!(c = strchr(line, ':'))) break;
		*c = 0, line = c + 1;
	}
	return n < max ? n : max;
}
static const char *gpg__algo(const char *a, const char *bits, const char *curve, char *buf, size_t n)
{
	int id = atoi(a);
	if (*curve) return curve;
	snprintf(buf, n, "%s%s", id == 1 ? "rsa" : id == 17 ? "dsa" : id == 16 ? "elg" : id == 19 ? "ecdsa" : id == 22 ? "ed25519" : "algo", id == 1 || id == 17 || id == 16 ? bits : "");
	return buf;
}
int netman_keys_gpg_parse(const char *colons, netman_kexp *out, int max)
{
	char *copy = strdup(colons ? colons : ""), *save = NULL, *line;
	int c = 0, prim = -1, skip = 0;
	if (!copy) return -ENOMEM;
	for (line = strtok_r(copy, "\n", &save); line; line = strtok_r(NULL, "\n", &save)) {
		char *f[20] = { 0 }, ab[24];
		int nf = gpg__split(line, f, 20);
		const char *t = f[0];
		if (!strcmp(t, "sec") || !strcmp(t, "ssb")) {
			netman_kexp *k;
			int sub = t[1] == 's' && t[2] == 'b';
			skip = nf > 1 && f[1][0] == 'r';	/* revoked: not a key anyone relies on */
			if (!sub) prim = -1;
			if (skip || nf < 7 || c >= max) { skip = 1; continue; }
			k = &out[c];
			memset(k, 0, sizeof *k);
			snprintf(k->kind, sizeof k->kind, "gpg");
			snprintf(k->name, sizeof k->name, "%s", f[4]);
			k->expires = f[6][0] ? (time_t)atoll(f[6]) : 0;
			snprintf(k->detail, sizeof k->detail, "%s %s", sub ? "subkey" : "key", gpg__algo(f[3], f[2], nf > 16 ? f[16] : "", ab, sizeof ab));
			netman_keys_state(k);
			if (!sub) prim = c;
			c++;
		} else if (!strcmp(t, "uid") && !skip && prim >= 0 && nf > 9 && !strstr(out[prim].detail, "  ")) {
			size_t l = strlen(out[prim].detail);
			snprintf(out[prim].detail + l, sizeof out[prim].detail - l, "  %s", f[9]);   /* the first user id names the key */
		}
	}
	free(copy);
	return c;
}

/* ---- ssh certificate: `Valid: from 2026-01-01T00:00:00 to 2026-12-31T23:59:59` (local time), `Valid: forever`, `Valid: before T`, `Valid: after T` ---- */
int netman_keys_cert_until(const char *text, time_t *until)
{
	const char *v = text ? strstr(text, "Valid:") : NULL, *p;
	struct tm tm;
	if (!v) return -ENOENT;
	v += 6;
	while (*v == ' ') v++;
	if (!strncmp(v, "forever", 7) || !strncmp(v, "after", 5)) return -ENOENT;
	p = !strncmp(v, "before ", 7) ? v + 7 : strstr(v, " to ");
	if (!p) return -ENOENT;
	if (p == strstr(v, " to ")) p += 4;
	memset(&tm, 0, sizeof tm);
	if (!strptime(p, "%Y-%m-%dT%H:%M:%S", &tm)) return -EINVAL;
	tm.tm_isdst = -1;
	*until = mktime(&tm);
	return *until == (time_t)-1 ? -EINVAL : 0;
}

/* ---- ssh directory ---- */
static int ssh__first_word(const char *path, char *o, size_t n)
{
	char line[512];
	FILE *f = fopen(path, "r");
	size_t i = 0;
	if (!f) return -errno;
	o[0] = 0;
	if (fgets(line, sizeof line, f)) {
		while (line[i] && line[i] != ' ' && line[i] != '\t' && line[i] != '\n' && i + 1 < n) o[i] = line[i], i++;
		o[i] = 0;
	}
	fclose(f);
	return 0;
}
/* "~/x" -> $HOME/x; under sudo the home of the invoking user, so `sudo netman keys status` reads their keys, not root's */
static const char *ssh__dir(char *o, size_t n)
{
	const char *d = netman_keys_ssh_dir, *home = getenv("HOME"), *su = getenv("SUDO_UID");
	if (d[0] != '~' || (d[1] && d[1] != '/')) return d;
	if (su && geteuid() == 0) {
		struct passwd *pw = getpwuid((uid_t)atol(su));
		if (pw && pw->pw_dir) home = pw->pw_dir;
	}
	if (!home || !*home) return d;
	snprintf(o, n, "%s%s", home, d + 1);
	return o;
}
static int ssh__scan(netman_kexp *out, int max)
{
	char dbuf[512];
	const char *dir = ssh__dir(dbuf, sizeof dbuf);
	DIR *d = opendir(dir);
	struct dirent *e;
	int c = 0;
	if (!d) return 0;
	while ((e = readdir(d)) && c < max) {
		size_t l = strlen(e->d_name);
		char pub[512], base[256], type[64], cb[2048];
		struct stat st;
		netman_kexp *k = &out[c];
		int cert;
		if (l < 5 || l >= sizeof base || strcmp(e->d_name + l - 4, ".pub")) continue;
		cert = l > 9 && !strcmp(e->d_name + l - 9, "-cert.pub");
		memcpy(base, e->d_name, l - 4), base[l - 4] = 0;
		snprintf(pub, sizeof pub, "%s/%s", dir, e->d_name);
		memset(k, 0, sizeof *k);
		snprintf(k->kind, sizeof k->kind, "ssh");
		snprintf(k->name, sizeof k->name, "%s", cert ? e->d_name : base);
		if (ssh__first_word(pub, type, sizeof type) < 0 || !type[0]) continue;
		if (cert) {
			char *argv[] = { "ssh-keygen", "-L", "-f", pub, NULL };
			time_t until;
			nl_exec(argv, NULL, cb, sizeof cb);
			if (netman_keys_cert_until(cb, &until) == 0) k->expires = until;
			snprintf(k->detail, sizeof k->detail, "certificate %s", strncmp(type, "ssh-", 4) ? type : type + 4);
		} else {
			char priv[512];
			snprintf(priv, sizeof priv, "%s/%s", dir, base);
			if (stat(priv, &st) < 0 || !S_ISREG(st.st_mode)) continue;   /* a public key alone is not a secret */
			snprintf(k->detail, sizeof k->detail, "%s  mode %04o  age %ld days%s", strncmp(type, "ssh-", 4) ? type : type + 4, (unsigned)(st.st_mode & 0777),
			         (long)((netman_lic_now() - st.st_mtime) / 86400), st.st_mode & 077 ? "  (private key readable by others)" : "");
			k->state = st.st_mode & 077 ? 3 : 0;
		}
		netman_keys_state(k);
		c++;
	}
	closedir(d);
	return c;
}

static int keys__cmp(const void *a, const void *b)
{
	const netman_kexp *x = a, *y = b;
	int r = strcmp(x->kind, y->kind);
	return r ? r : strcmp(x->name, y->name);
}
int netman_keys_list(netman_kexp *out, int max)
{
	static netman_kexp cache[128];
	static int n;
	static time_t at;
	static const char *dir;
	time_t now = time(NULL);
	if (dir != netman_keys_ssh_dir || !at || now - at >= 60 || now < at) {   /* gpg and ssh-keygen are processes: not on every redraw */
		static char text[65536];   /* `timeout`: a gpg waiting for a database lock must not freeze the TUI; no timeout binary = no gpg rows */
		char *argv[] = { "timeout", "-k", "1", "2", "gpg", "--batch", "--no-tty", "--list-secret-keys", "--with-colons", NULL };
		n = ssh__scan(cache, 128);
		if (nl_exec(argv, NULL, text, sizeof text) == 0) {
			int g = netman_keys_gpg_parse(text, cache + n, 128 - n);
			if (g > 0) n += g;
		}
		qsort(cache, (size_t)n, sizeof *cache, keys__cmp);
		at = now, dir = netman_keys_ssh_dir;
	}
	if (n > max) return -ENOSPC;
	memcpy(out, cache, (size_t)n * sizeof *out);
	return n;
}

int netman_keys_status(FILE *f)
{
	static netman_kexp v[128];
	static netman_lic lv[64];
	int n = netman_keys_list(v, 128), nl = netman_lic_list(lv, 64), i, bad = 0;
	if (n < 0) return n;
	if (!n && nl <= 0) fprintf(f, "no ssh or gpg keys (looked in %s and in gpg), no licences in %s\n", netman_keys_ssh_dir, netman_lic_dir);
	for (i = 0; i < n; i++) {
		char when[16] = "never";
		if (v[i].expires) { struct tm tm; time_t last = v[i].expires - 1; localtime_r(&last, &tm); strftime(when, sizeof when, "%Y-%m-%d", &tm); }
		fprintf(f, "%-4s %-26s %-8s expires %-10s ", v[i].kind, v[i].name, v[i].state == 2 ? "EXPIRED" : v[i].state == 1 ? "EXPIRING" : v[i].state == 3 ? "WEAK" : "valid", when);
		if (v[i].expires) fprintf(f, "(%d day%s %s)  ", v[i].days < 0 ? -v[i].days : v[i].days, (v[i].days == 1 || v[i].days == -1) ? "" : "s", v[i].days < 0 ? "ago" : "left");
		fprintf(f, "%s\n", v[i].detail);
		if (v[i].state) bad++;
	}
	for (i = 0; i < (nl > 0 ? nl : 0); i++) {
		char when[16] = "never";
		if (lv[i].expires) { struct tm tm; time_t last = lv[i].expires - 86400; gmtime_r(&last, &tm); strftime(when, sizeof when, "%Y-%m-%d", &tm); }
		fprintf(f, "%-4s %-26s %-8s expires %-10s ", "lic", lv[i].name, lv[i].state == 2 ? "EXPIRED" : lv[i].state == 1 ? "EXPIRING" : "valid", when);
		if (lv[i].expires) fprintf(f, "(%d day%s %s)  ", lv[i].days < 0 ? -lv[i].days : lv[i].days, (lv[i].days == 1 || lv[i].days == -1) ? "" : "s", lv[i].days < 0 ? "ago" : "left");
		fprintf(f, "%s", lv[i].holder);
		if (lv[i].owner[0]) fprintf(f, "%sowner %s", lv[i].holder[0] ? "  " : "", lv[i].owner);
		if (lv[i].cost > 0) fprintf(f, "  %.2f%s%s", lv[i].cost, lv[i].currency[0] ? " " : "", lv[i].currency);
		fputc('\n', f);
		if (lv[i].state) bad++;
	}
	if (nl > 0) netman_lic_budget(f, lv, nl);
	return bad;
}
