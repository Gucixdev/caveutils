/* keys.c tests - no gpg, no ssh-keygen, nothing real is read: made-up listings, a temp directory, a fake clock.
 *
 *   cc -std=gnu11 -Wall -Wextra -Wno-format-truncation -O1 -Isrc/mods -Isrc/mods/vpn -o /tmp/keys_test tests/keys_test.c src/mods/keys.c src/mods/bonding.c src/mods/{netlink,nl_bond,nl_bridge,nl_vlan,nl_route,nl_link,nl_dot1x,wol,tether,licence}.c && /tmp/keys_test
 */
#define _GNU_SOURCE
#define NETMAN_NET_IMPLEMENTATION   /* netlink.c wants the net.h functions; the test does not use them */
#include "../src/mods/net.h"
#include "keys.h"
#include "licence.h"
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static int fails, checks;
#define CHECK(c, ...) do { checks++; if (!(c)) { fails++; printf("FAIL %s:%d  %s\n      ", __FILE__, __LINE__, #c); printf(__VA_ARGS__); printf("\n"); } } while (0)

#define NOW 1800000000L	/* 2027-01-15 08:00:00 UTC */
static time_t fake(void) { return NOW; }

static const char GPG[] =
	"tru::1:1700000000:0:3:1:5\n"
	"sec:u:255:22:AAAA111122223333:1600000000:1900000000:::u:::scESC:::+:::ed25519:::0:\n"      /* expires far away */
	"fpr:::::::::AAAA111122223333AAAA111122223333AAAA1111:\n"
	"uid:u::::1600000000::HASH1::Test Person <test@example.invalid>::::::::::0:\n"
	"ssb:u:255:18:BBBB111122223333:1600000000:1801000000:::::e:::+:::cv25519::\n"                /* subkey: 11.6 days left = 11 whole days */
	"sec:e:3072:1:CCCC111122223333:1500000000:1700000000:::u:::scESC:::+:::::::0:\n"             /* expired, rsa */
	"uid:e::::1500000000::HASH2::Old Key <old@example.invalid>::::::::::0:\n"
	"sec:u:255:22:DDDD111122223333:1600000000::::::u:::scESC:::+:::ed25519:::0:\n"               /* never expires */
	"uid:u::::1600000000::HASH3::Forever <f@example.invalid>::::::::::0:\n"
	"sec:r:255:22:EEEE111122223333:1600000000:1900000000:::u:::scESC:::+:::ed25519:::0:\n"       /* revoked: skipped */
	"uid:r::::1600000000::HASH4::Revoked <r@example.invalid>::::::::::0:\n"
	"ssb:r:255:18:FFFF111122223333:1600000000:1900000000:::::e:::+:::cv25519::\n";               /* its subkey: skipped too */

int main(void)
{
	netman_kexp k[16];
	int n, i;
	time_t until;
	char dir[] = "/tmp/keys_test.XXXXXX", p[512];
	netman_lic_now = fake;
	netman_keys_warn_days = 30;

	n = netman_keys_gpg_parse(GPG, k, 16);
	CHECK(n == 4, "4 keys (2 sec + 1 ssb + 1 never; revoked skipped), got %d", n);
	CHECK(n == 4 && !strcmp(k[0].name, "AAAA111122223333") && k[0].state == 0 && k[0].expires == 1900000000, "primary %s state %d", k[0].name, k[0].state);
	CHECK(n == 4 && strstr(k[0].detail, "ed25519") && strstr(k[0].detail, "Test Person"), "detail: %s", k[0].detail);
	CHECK(n == 4 && !strcmp(k[1].name, "BBBB111122223333") && k[1].state == 1 && k[1].days == 11, "subkey inside the warn window: state %d days %d", k[1].state, k[1].days);
	CHECK(n == 4 && !strncmp(k[1].detail, "subkey", 6) && !strstr(k[1].detail, "Person"), "subkey detail: %s", k[1].detail);
	CHECK(n == 4 && k[2].state == 2 && k[2].days < 0 && strstr(k[2].detail, "rsa3072") && strstr(k[2].detail, "Old Key"), "expired: state %d days %d %s", k[2].state, k[2].days, k[2].detail);
	CHECK(n == 4 && k[3].expires == 0 && k[3].days == 99999 && k[3].state == 0, "never: days %d state %d", k[3].days, k[3].state);
	CHECK(netman_keys_gpg_parse("", k, 16) == 0 && netman_keys_gpg_parse(NULL, k, 16) == 0, "empty listing");
	CHECK(netman_keys_gpg_parse(GPG, k, 2) == 2, "max respected");
	CHECK(netman_keys_gpg_parse("gpg: error\nsec:u\nnonsense\n", k, 16) == 0, "short and junk lines are ignored");

	/* the window edges: expires exactly now = expired; one day plus a second left with warn 1 = valid */
	memset(&k[0], 0, sizeof k[0]); k[0].expires = NOW;          netman_keys_state(&k[0]); CHECK(k[0].state == 2, "at the second: expired, got %d", k[0].state);
	memset(&k[0], 0, sizeof k[0]); k[0].expires = NOW + 86401;  netman_keys_warn_days = 1; netman_keys_state(&k[0]); CHECK(k[0].state == 0 && k[0].days == 1, "1 day left, warn 1: valid, got %d/%d", k[0].state, k[0].days);
	netman_keys_warn_days = 30;

	/* ssh-keygen -L text */
	CHECK(netman_keys_cert_until("x.pub:\n        Type: ssh-ed25519-cert-v01@openssh.com user certificate\n        Valid: from 2026-01-01T00:00:00 to 2027-02-03T04:05:06\n        Principals:\n", &until) == 0, "window parsed");
	{ struct tm tm; localtime_r(&until, &tm); CHECK(tm.tm_year == 127 && tm.tm_mon == 1 && tm.tm_mday == 3 && tm.tm_hour == 4 && tm.tm_min == 5 && tm.tm_sec == 6, "until = %04d-%02d-%02d %02d:%02d:%02d", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec); }
	CHECK(netman_keys_cert_until("        Valid: before 2027-02-03T04:05:06\n", &until) == 0, "before T");
	CHECK(netman_keys_cert_until("        Valid: forever\n", &until) < 0, "forever = no expiry");
	CHECK(netman_keys_cert_until("        Valid: after 2026-01-01T00:00:00\n", &until) < 0, "after T = no expiry");
	CHECK(netman_keys_cert_until("no such line\n", &until) < 0 && netman_keys_cert_until(NULL, &until) < 0, "no Valid line");
	CHECK(netman_keys_cert_until("        Valid: from 2026-13-45 to nonsense\n", &until) < 0, "garbage date");

	/* a temp ~/.ssh: a good key, a key others can read, a public key alone, a stray file */
	CHECK(mkdtemp(dir) != NULL, "mkdtemp");
	netman_keys_ssh_dir = dir;
#define PUT(name, mode, text) do { FILE *f; snprintf(p, sizeof p, "%s/%s", dir, name); f = fopen(p, "w"); if (f) { fputs(text, f); fclose(f); } chmod(p, mode); } while (0)
	PUT("good", 0600, "PRIVATE\n");           PUT("good.pub", 0644, "ssh-ed25519 AAAA comment\n");
	PUT("loose", 0644, "PRIVATE\n");          PUT("loose.pub", 0644, "ssh-rsa AAAA comment\n");
	PUT("only.pub", 0644, "ssh-ed25519 AAAA nokey\n");
	PUT("known_hosts", 0644, "host key\n");
	n = netman_keys_list(k, 16);
	{
		int ssh = 0, good = -1, loose = -1;
		for (i = 0; i < n; i++) if (!strcmp(k[i].kind, "ssh")) { ssh++; if (!strcmp(k[i].name, "good")) good = i; if (!strcmp(k[i].name, "loose")) loose = i; }
		CHECK(ssh == 2, "2 ssh rows (the lone .pub and known_hosts are not keys), got %d", ssh);
		CHECK(good >= 0 && k[good].state == 0 && k[good].days == 99999 && strstr(k[good].detail, "ed25519") && strstr(k[good].detail, "0600"), "good: %s", good >= 0 ? k[good].detail : "missing");
		CHECK(loose >= 0 && k[loose].state == 3 && strstr(k[loose].detail, "readable by others"), "loose: %s", loose >= 0 ? k[loose].detail : "missing");
	}
	{
		FILE *o = fopen("/dev/null", "w");
		int bad = netman_keys_status(o);
		fclose(o);
		CHECK(bad >= 1, "status counts the weak key, got %d", bad);
	}
	snprintf(p, sizeof p, "rm -r %s", dir);   /* the test's own scratch dir under /tmp */
	if (system(p)) {}

	printf("%d checks, %d failed\n", checks, fails);
	return fails != 0;
}
