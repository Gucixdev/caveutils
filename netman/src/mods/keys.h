/* keys.h - read-only expiry dates of SSH keys and certificates and of GPG keys, next to the licence expiry (licence.h).
 * Real .c: keys.c. netman never creates, changes or prints a key: it reads file modes and dates, and runs two programs
 * without a shell: `ssh-keygen -L -f FILE` (certificates only) and `timeout 2 gpg --list-secret-keys --with-colons` (a gpg that waits for a lock is cut off). A missing program
 * means no rows of that kind, not an error.
 *
 *   ssh  FILE.pub with a private key beside it: the key type, the file mode (state 3 when group/other can read the private key)
 *        and its age. FILE-cert.pub: the "Valid:" window of the certificate = the expiry. A plain key has no expiry (days 99999).
 *   gpg  every primary secret key (sec) and subkey (ssb): the expiry from field 7 of the colon listing, empty = never. Revoked: skipped.
 * State, like the licences: 0 valid, 1 expiring (inside keys.warn_days), 2 expired, 3 private key readable by others.
 */
#ifndef NETMAN_KEYS_H
#define NETMAN_KEYS_H
#include <stdio.h>
#include <time.h>

typedef struct {
	char kind[8];		/* "ssh" | "gpg" */
	char name[64];		/* file name without .pub / GPG key id */
	char detail[112];	/* type, owner, mode, age */
	time_t expires;		/* first second NOT valid; 0 = never */
	int days;		/* whole days left (negative once expired); 99999 = never */
	int state;		/* 0 valid, 1 expiring, 2 expired, 3 weak file mode */
} netman_kexp;

extern const char *netman_keys_ssh_dir;	/* "~/.ssh" (the config expands ~) */
extern int netman_keys_warn_days;	/* 30 */

void netman_keys_state(netman_kexp *k);					/* days and state from k->expires (clock: netman_lic_now) */
int netman_keys_gpg_parse(const char *colons, netman_kexp *out, int max);	/* count; text of `gpg --with-colons`, pure */
int netman_keys_cert_until(const char *text, time_t *until);		/* 0 and the end of the window, -ENOENT when it says forever / has no Valid line */
int netman_keys_list(netman_kexp *out, int max);			/* ssh then gpg, sorted by kind and name; cached 60 s */
int netman_keys_status(FILE *f);					/* prints a table, returns the number not valid */
#endif
