/* help.c - help for the CLI, the man page and the TUI popup, all generated from the nc_table in cli.h (+ the NC_KEYS table in config.h).
 * Included by netman.c after cli.h (one translation unit); nothing here is typed twice.
 *
 *   netman help              every command, grouped
 *   netman help wifi         one group;  netman help wifi connect   one command in full;  netman help tui   the TUI keys;  netman help config   the settings
 *   netman help --man        the man page (src/netman.1 is this output; tests/cli_test.c checks they match)
 */

/* the TUI keys: the popup (?) shows exactly these lines; lines that start in column 0 are headings */
static const char *const nc_tui_help[] = {
	"GENERAL",
	"  tab / shift-tab, h l, 1-5   switch tab (tabs of modules disabled in config are hidden)",
	"  j k, arrows, PgUp PgDn      move;  g G  first / last",
	"  /                           filter by name",
	"  + -                         refresh interval of the tab: shorter / longer (500 ms .. 60 s, saved as tui.refresh_ms).",
	"                              There is no refresh key: the tab re-reads itself every interval; Wi-Fi asks the radio for a real scan every 30 s",
	"  i                           details popup for the selected row;  I  toggle the big \"all info\" view",
	"                              (replaces the list; j k pick another row, PgUp PgDn scroll, esc / I close)",
	"  ?                           this help;  q  quit",
	"WI-FI",
	"  enter    connect: known networks join at once; others ask for the passphrase",
	"           (masked; tab shows/hides it); open networks ask for confirmation;",
	"           802.1X asks identity then password; a wrong password says so and offers a retry",
	"  i        details: BSSIDs, security (pairwise / group / AKM), WPS, channel/width, signal, noise, rx/tx bitrate,",
	"           first/last seen, roam history, IP/gateway/DNS/lease, link speed, rx/tx;  I  the same plus the raw backend text",
	"  s        cycle sort: signal / name / secured first / open first;  o  all / only open / only secured",
	"  d x a    disconnect / forget / toggle autoconnect;  w  WPS;  H  hotspot",
	"  Signal is dBm and percent (green good, yellow ok, red weak); a lock marks security,",
	"  OPEN networks get a warning colour. Without Unicode: [*] and open.",
	"BLUETOOTH",
	"  enter conn/disc   p pair   t trust   x remove   s scan   o power   i details   I all info (adds the adapter:",
	"  powered, discoverable, pairable, paired/connected counts)",
	"ETHERNET / IP",
	"  addresses, gateway, DNS, lease, link speed and live rx/tx per interface;  i  details: driver, MAC, MTU,",
	"  speed/duplex, link detected, IPv4/IPv6, DHCP server and lease times, rx/tx rates and errors;  I  adds sysfs",
	"VPN",
	"  Profiles are <dir>/NAME.conf (WireGuard) or NAME.ovpn; dir = /etc/netman/vpn or env NETMAN_VPN_CONF_DIR.",
	"  An empty list names the directory; add a profile with  netman vpn import FILE [NAME].",
	"  enter    up / down the selected profile (also turns the kill switch on when vpn.killswitch = yes)",
	"  K        toggle the nftables kill switch;  i  details: endpoint, allowed ips, handshake age, transfer, split tunnel",
	"  States: up, down, connecting, failed; locked = unreadable (run as root), untrusted = file must be root/self",
	"  owned and not group/world writable. Creating tunnels needs root: with VPN profiles present the TUI asks sudo.",
	"LINKS (only while one of bridge / vlan / route / link / dot1x / tether is enabled)",
	"  read-only status: bonds, bridges, vlans, uplinks (ECMP) and tethering (when tether.enabled), from the saved .ent",
	"  profiles and the live kernel state;  i  details of the selected row;  I  the same plus the raw profile text.",
	"  Changes are made with  netman bridge|vlan|route|link|dot1x|tether ...",
	"ACCESS (while ssh, mesh, keys or licence is enabled)",
	"  one read-only list: ssh profiles and mesh networks, the expiry of SSH keys, SSH certificates and GPG keys, and the",
	"  licences with owner and cost;  i  details of the selected row. Same data as  netman ssh status | mesh status | keys status.",
	"SETTINGS (its own tab, last in the tab bar: every netman.conf key, same data as `netman settings`)",
	"  one scrolling list under category headers: Modules (the on/off switch of every module) first, then one category per area; a module's",
	"  category is listed only while it is enabled. The search bar is the line under the tab bar.",
	"  j k move;  h l jump to the previous / next category;  tab / shift-tab / 1-5 change the main tab;  / search all settings;  esc clears the search;  q quit",
	"  enter / space   toggle a yes/no, cycle a choice, edit text and numbers (enter saves, esc cancels, errors show as you type)",
	"  + -  step a number or cycle a choice backwards;  e  edit any value as text;  d  back to the default (removes the line)",
	"  mouse: click a tab or a row, click the selected row again to change it, wheel scrolls",
	"  Each change is saved at once to ~/.config/netman/netman.conf (atomic, comments kept) and applied live, except rows",
	"  marked \"restart needed\" (a daemon or tor process reads them at start). The right column and the line under the list",
	"  say where the value comes from (default, system /etc, user, env = an environment variable that overrides the file).",
	"HEADER (row 2, every tab)",
	"  wifi / bt status, hostname, default route (iface via gateway), ip (pub = a public address), dns,",
	"  and the network score 0-100 with its reasons (rtt, loss, dBm). The score is measured in the background",
	"  (3 pings to the gateway); \"ping n/a\" = the kernel does not allow unprivileged ICMP. A field the system",
	"  does not report is shown as -. On a narrow terminal the lowest-priority fields are dropped.",
	"DASHBOARD",
	"  the first tab: Wi-Fi, Ethernet (rx/tx), Bluetooth, VPN, Tor and the nearest expiries on one read-only panel;",
	"  j k scroll, enter opens the tab of the selected line. tui.dashboard = no hides it",
};
#define NC_NTUIHELP ((int)(sizeof nc_tui_help / sizeof *nc_tui_help))

/* one-paragraph notes per command group: `netman help GROUP` and the man page */
static const struct { const char *group, *text; } nc_group_notes[] = {
	{ "ent", "the old all-in-one name of the link-module commands (bridge, vlan, route, link, dot1x, tether), kept so scripts keep working; each profile is gated by its own module's enabled switch. "
	         "Profiles are NAME.ent files (\"key = value\", same syntax as net profiles) in the netman config directory. `ent apply` applies every profile of an enabled module in dependency order." },
	{ "bridge", "bridges with STP and vlan filtering. Profiles NAME.ent (kind bridge). Switched by bridge.enabled (off by default: it creates links)." },
	{ "vlan", "vlans and QinQ, macvlan, ipvlan, veth pairs, dummy devices. Profiles NAME.ent. Switched by vlan.enabled (off by default)." },
	{ "route", "routes, policy rules and tables, ECMP multi-uplink failover with per-uplink probes (route.probe_ms). Profiles NAME.ent. Switched by route.enabled (off by default: it changes the routing table)." },
	{ "link", "per-link settings: ethtool, MTU, IPv6 prefix delegation / sysctls, Wake-on-LAN. Profiles NAME.ent. Switched by link.enabled (off by default)." },
	{ "dot1x", "wired 802.1X: one wpa_supplicant per interface, profiles stored 0600. Switched by dot1x.enabled (off by default)." },
	{ "tether", "USB / Bluetooth tethering: detection and share-out. The share-out uses its own nft table `inet netman_tether` (firewall.h replaces `inet netman`, so the two never clobber each other); an accept there cannot override a drop in another table, so a strict firewall must allow the downstream interface itself. Switched by tether.enabled (off by default)." },
	{ "settings", "the settings schema (src/settings.c) as commands: list, get, set, toggle, reset, check, a JSON API (--dump-api) and dmenu helpers (menu | dmenu | pick). The Settings tab of the TUI shows the same data. Writes go to ~/.config/netman/netman.conf only, atomically, comments kept." },
	{ "licence", "licence files NAME.lic with expiry, owner and cost, the expiry check and the renewals budget (exit 1 when anything expires soon), and hook-driven renewal. Switched by licence.enabled." },
	{ "key", "WireGuard key rotation (NAME.key in licence.dir). Switched by licence.enabled." },
	{ "keys", "read-only expiry dates: SSH keys and certificates (keys.dir), GPG keys and subkeys (gpg --list-secret-keys) and the licences, in one table; exit 1 when any is expiring, expired or has a private key readable by others. The Links tab shows the same rows. Switched by keys.enabled." },
	{ "wol", "Wake-on-LAN magic packet. Switched by link.enabled." },
	{ "wg", "native WireGuard over generic netlink (src/mods/wireguard.c), no wg binary: keys and live peer edits on a running interface (add, delete, new endpoint: the other peers keep their sessions). Profiles and routes stay with the vpn commands. Switched by wireguard.enabled; with it off only OpenVPN profiles come up." },
};
#define NC_NGROUPNOTES ((int)(sizeof nc_group_notes / sizeof *nc_group_notes))
static const char *nc_group_note(const char *g, int l)
{
	for (int i = 0; i < NC_NGROUPNOTES; i++) if ((int)strlen(nc_group_notes[i].group) == l && !strncmp(nc_group_notes[i].group, g, (size_t)l)) return nc_group_notes[i].text;
	return NULL;
}

static int nc_group_len(const char *name) { const char *s = strchr(name, ' '); return s ? (int)(s - name) : (int)strlen(name); }

/* edit distance of two short words (anything longer than 31 chars counts as far away) */
static int nc_dist(const char *a, const char *b)
{
	int la = (int)strlen(a), lb = (int)strlen(b), row[32];
	if (la > 31 || lb > 31) return 99;
	for (int j = 0; j <= lb; j++) row[j] = j;
	for (int i = 1; i <= la; i++) {
		int diag = row[0];
		row[0] = i;
		for (int j = 1; j <= lb; j++) {
			int up = row[j], m = diag + (a[i - 1] == b[j - 1] ? 0 : 1);
			if (row[j] + 1 < m) m = row[j] + 1;
			if (row[j - 1] + 1 < m) m = row[j - 1] + 1;
			row[j] = m; diag = up;
		}
	}
	return row[lb];
}

static void nc_help_row(FILE *o, const nc_cmd *c, int width);

/* argv[1..] matched no table row: say what is wrong and what to type instead. A bare group (`netman wifi`) lists its commands. Returns the exit code (2). */
static int nc_unknown(int argc, char **argv)
{
	const char *w = argv[1], *best = NULL;
	int wl = (int)strlen(w), bd = 3, isgroup = 0;
	for (int i = 0; i < NC_NTABLE; i++) {
		const nc_cmd *c = &nc_table[i];
		char g[32];
		int gl = nc_group_len(c->name), d;
		if (gl == wl && !strncmp(c->name, w, (size_t)wl)) isgroup = 1;
		if (gl > 31 || c->name[0] == '-') continue;
		memcpy(g, c->name, (size_t)gl); g[gl] = 0;
		d = nc_dist(w, g);
		if (d < bd) { bd = d; best = c->name; }
	}
	if (isgroup) {
		if (argc == 2) fprintf(stderr, "netman: '%s' needs a command:\n\n", w);
		else fprintf(stderr, "netman: unknown command '%s %s'\n\n", w, argv[2]);
		for (int i = 0; i < NC_NTABLE; i++)   /* only the rows: `help config` would print every key */
			if (nc_group_len(nc_table[i].name) == wl && !strncmp(nc_table[i].name, w, (size_t)wl)) nc_help_row(stderr, &nc_table[i], 52);
		fprintf(stderr, "\nnetman help %s for details\n", w);
		return 2;
	}
	fprintf(stderr, "netman: unknown command '%s'", w);
	if (best && w[0] != '-') fprintf(stderr, " (did you mean '%.*s'?)", nc_group_len(best), best);
	fputs("\ntry: netman help\n", stderr);
	return 2;
}

static void nc_help_row(FILE *o, const nc_cmd *c, int width)
{
	char left[200];
	snprintf(left, sizeof left, "netman %s%s%s", c->name, *c->args ? " " : "", c->args);
	if ((int)strlen(left) > width) fprintf(o, "  %s\n  %*s%s\n", left, width + 2, "", c->sum);
	else fprintf(o, "  %-*s  %s\n", width, left, c->sum);
}

static void nc_help_flags(FILE *o, int k)
{
	if (nset_restart(k)) fputs("  [restart needed]", o);
	if (nset_needs_root(k)) fputs("  [acting on it needs root]", o);
}

/* every setting, grouped by the page of the Settings tab (the schema in settings.c decides the grouping and the flags) */
static void nc_help_config(FILE *o)
{
	fprintf(o, "settings (netman settings list|get|set|toggle|reset|check|menu|pick; netman config show; files /etc/netman/netman.conf and ~/.config/netman/netman.conf; env NETMAN_SECTION_KEY)\n");
	for (int t = 0; t < nset_ntabs(); t++) {
		fprintf(o, "\n%s\n", nset_tabname(t));
		for (int k = 0; k < NC_N; k++) {
			char full[64];
			if (nset_tab_index(k) != t) continue;
			netman_config_fullname(k, full, sizeof full);
			fprintf(o, "  %-24s %-28s default %s\n      %s", full, netman_config_type(k), netman_config_default(k), netman_config_doc(k));
			nc_help_flags(o, k);
			fputc('\n', o);
		}
	}
}

static void nc_help_all(FILE *o)
{
	const char *last = "";
	int lastl = 0;
	fputs("netman - network and Bluetooth manager (a NetworkManager + bluez drop-in)\n", o);
	for (int i = 0; i < NC_NTABLE; i++) {
		const nc_cmd *c = &nc_table[i];
		int l = nc_group_len(c->name);
		if (l != lastl || strncmp(last, c->name, l)) { fputc('\n', o); last = c->name; lastl = l; }
		nc_help_row(o, c, 52);
	}
	fputs("\nnetman help GROUP|COMMAND for details; help tui for the TUI keys; help config for every setting.\n"
	      "Commands that need root re-run themselves through sudo (privileges.sudo). A module switched off in config is skipped with a message.\n", o);
}

static int nc_help_topic(FILE *o, const char *t)
{
	int found = 0, tl = (int)strlen(t);
	if (!strcmp(t, "tui")) { for (int i = 0; i < NC_NTUIHELP; i++) fprintf(o, "%s\n", nc_tui_help[i]); return 0; }
	if (!strcmp(t, "config")) { nc_help_config(o); return 0; }
	for (int i = 0; i < NC_NTABLE; i++) {   /* an exact command: full text */
		const nc_cmd *c = &nc_table[i];
		if (!strcmp(c->name, t) && strcmp(t, "settings")) {   /* "settings" is also a group: its rows and the key list below */
			fprintf(o, "netman %s%s%s\n  %s\n", c->name, *c->args ? " " : "", c->args, c->sum);
			if (*c->help) fprintf(o, "\n  %s\n", c->help);
			fprintf(o, "\n  needs root: %s\n", c->root == NM_ROOT_YES ? "yes (re-runs through sudo)" : c->root == NM_ROOT_WPA ? "only with wpa_supplicant when its socket is closed to you" : "no");
			if (c->module) fprintf(o, "  switched by config key %s.enabled\n", c->module);
			return 0;
		}
	}
	for (int i = 0; i < NC_NTABLE; i++) {   /* a group */
		const nc_cmd *c = &nc_table[i];
		if (nc_group_len(c->name) == tl && !strncmp(c->name, t, tl)) {
			if (!found && nc_group_note(t, tl)) fprintf(o, "%s\n\n", nc_group_note(t, tl));
			nc_help_row(o, c, 52); found = 1;
		}
	}
	if (found && !strcmp(t, "settings")) { fputc('\n', o); nc_help_config(o); }
	return found ? 0 : 1;
}

/* roff text: escape \ and -, protect a leading . or ' */
static void nc_roff(FILE *o, const char *s)
{
	if (*s == '.' || *s == '\'') fputs("\\&", o);
	for (; *s; s++) { if (*s == '\\') fputs("\\e", o); else if (*s == '-') fputs("\\-", o); else fputc(*s, o); }
}

static void nc_help_man(FILE *o)
{
	fputs(".TH NETMAN 1 \"\" \"netman\" \"User Commands\"\n.SH NAME\nnetman \\- network and Bluetooth manager, a NetworkManager and bluez drop-in\n"
	      ".SH SYNOPSIS\n.B netman\n[\\fICOMMAND\\fR [\\fIARGS\\fR]]\n.br\n.B netman \\-tui\n"
	      ".SH DESCRIPTION\nWithout a command netman prints the status of interfaces, Wi\\-Fi, Bluetooth and VPN.\n"
	      "Commands that need root re\\-run themselves through sudo (config key privileges.sudo).\n"
	      "A module switched off in the config file is skipped with a message such as \\(lqwifi disabled in config\\(rq.\n"
	      "This page is generated from the command table (\\fBnetman help \\-\\-man\\fR).\n.SH COMMANDS\n", o);
	for (int i = 0; i < NC_NTABLE; i++) {
		const nc_cmd *c = &nc_table[i];
		fprintf(o, ".TP\n.B netman ");
		nc_roff(o, c->name);
		if (*c->args) { fputs(" ", o); nc_roff(o, c->args); }
		fputs("\n", o);
		nc_roff(o, c->sum);
		if (*c->help) { fputs(". ", o); nc_roff(o, c->help); }
		fputs("\n", o);
	}
	fputs(".SH COMMAND GROUPS\n", o);
	for (int i = 0; i < NC_NGROUPNOTES; i++) { fputs(".TP\n.B ", o); nc_roff(o, nc_group_notes[i].group); fputs("\n", o); nc_roff(o, nc_group_notes[i].text); fputs("\n", o); }
	fputs(".SH TUI\nStart it with \\fBnetman \\-tui\\fR; \\fB?\\fR inside shows the same text:\n.nf\n", o);
	for (int i = 0; i < NC_NTUIHELP; i++) { nc_roff(o, nc_tui_help[i]); fputs("\n", o); }
	fputs(".fi\n.SH CONFIGURATION\nSettings come from defaults, \\fI/etc/netman/netman.conf\\fR, \\fI~/.config/netman/netman.conf\\fR and the environment variables "
	      "\\fBNETMAN_\\fISECTION\\fB_\\fIKEY\\fR, later ones win. \\fBnetman config show\\fR lists every value and where it came from; "
	      "\\fBnetman config check\\fR validates; \\fBnetman config set\\fR and \\fBtoggle\\fR edit the user file.\n", o);
	for (int k = 0; k < NC_N; k++) {
		char full[64];
		netman_config_fullname(k, full, sizeof full);
		fprintf(o, ".TP\n.B %s\n", full);
		nc_roff(o, netman_config_doc(k));
		fputs(" Default: ", o); nc_roff(o, netman_config_default(k)); fputs(".", o);
		if (nset_restart(k)) fputs(" Restart needed.", o);
		if (nset_needs_root(k)) fputs(" Acting on it needs root.", o);
		fputs(" Panel tab: ", o); nc_roff(o, nset_tab(k)); fputs(".\n", o);
	}
	fputs(".SH FILES\n.I /etc/netman/netman.conf\n.br\n.I ~/.config/netman/netman.conf\n.br\n.I /etc/netman/NAME.conf\n(network profiles)\n.SH SEE ALSO\nnetman.conf.example\n", o);
}

static int h_help(const nc_cmd *c, int n, char **a)
{
	char t[128] = "";
	(void)c;
	if (n > 0 && !strcmp(a[0], "--man")) { nc_help_man(stdout); return 0; }
	if (n == 0) { nc_help_all(stdout); return 0; }
	for (int i = 0; i < n; i++) { if (i) strncat(t, " ", sizeof t - strlen(t) - 1); strncat(t, a[i], sizeof t - strlen(t) - 1); }
	if (nc_help_topic(stdout, t)) { fprintf(stderr, "netman: no help for '%s'\n", t); nc_help_all(stderr); return 2; }
	return 0;
}
