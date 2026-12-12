/* cli.h - the netman command line: ONE table drives dispatch, root decision, disabled-module check, `netman help` and the man page.
 *
 * Each row: name (words), args spec, handler, root flag (priv.h), module (config section whose `enabled` gates it), summary, long help.
 * Matching is by words, longest name wins: "net profile save a b" runs the row "net profile save" with args {a, b}.
 * Included once by netman.c after all the mods (single translation unit, like the stb headers); help.c needs the table.
 */
#ifndef NETMAN_CLI_H
#define NETMAN_CLI_H

typedef struct nc_cmd {
	const char *name, *args;
	int (*fn)(const struct nc_cmd *c, int n, char **a);
	int root;               /* NM_ROOT_* */
	const char *module;     /* config section gating the row, or NULL */
	const char *sum, *help; /* one line; longer text (may be "") */
} nc_cmd;

static netman_config nc_cfg;      /* the effective configuration, loaded once in main */

#define NETMAN_VERSION "0.1.0"
static int nc_usage(const nc_cmd *c) { fprintf(stderr, "usage: netman %s %s\n", c->name, c->args); return 2; }

/* ---- config -> module globals ------------------------------------------------------------------------------------- */

static int nc_vpn_type_on(const char *type)
{
	static const struct { const char *t; int k; } m[] = { { "openvpn", NC_VPN_OPENVPN }, { "ipsec", NC_VPN_IPSEC }, { "l2tp", NC_VPN_L2TP }, { "openconnect", NC_VPN_OPENCONNECT }, { "sstp", NC_VPN_SSTP } };
	for (unsigned i = 0; i < sizeof m / sizeof *m; i++) if (!strcmp(type, m[i].t)) return netman_config_bool(&nc_cfg, m[i].k);
	return 1;
}
static char nc_probe_host[160], nc_probe_path[256];
static void nc_apply(const netman_config *c)
{
	const char *b = netman_config_str(c, NC_WIFI_BACKEND), *d = netman_config_str(c, NC_NET_DNS_MODE), *u = netman_config_str(c, NC_ROAM_PROBE_URL);
	int port = 80;
	netman_vpn_env();
	netman_vpn_enabled_cb = nc_vpn_type_on;
	{ const char *e = getenv("NETMAN_CONF_DIR"); if (e && *e) netman_conf_dir = e; }   /* profile directory (NAME.conf / NAME.ent), default /etc/netman: relocation and tests */
	netman_lic_dir = netman_config_str(c, NC_LIC_DIR);
	netman_lic_warn_days = netman_config_int(c, NC_LIC_WARN);
	netman_keys_ssh_dir = netman_config_str(c, NC_KEYS_DIR);
	netman_keys_warn_days = netman_config_int(c, NC_KEYS_WARN);
	netman_lic_renew_hook = netman_config_str(c, NC_LIC_RENEW_HOOK);
	netman_lic_apply_hook = netman_config_str(c, NC_LIC_APPLY_HOOK);
	netman_wifi_backend(!strcmp(b, "iwd") ? 1 : !strcmp(b, "wpa") ? 2 : 0);
	netman_dns_mode = !strcmp(d, "resolvconf") ? 1 : !strcmp(d, "resolved") ? 2 : 0;
	netman_state_dir = netman_config_str(c, NC_NET_STATE_DIR);
	netman_metrics_dir = netman_config_str(c, NC_METRICS_DIR);
	if (netman_config_bool(c, NC_ROAM_PROBE) && *u && !netman_config_split_url(u, nc_probe_host, sizeof nc_probe_host, &port, nc_probe_path, sizeof nc_probe_path)) {
		netman_probe_host = nc_probe_host; netman_probe_path = nc_probe_path; netman_probe_port = port;
	} else netman_probe_host = "";
}

/* 1 when the VPN profile dir holds a *.conf / *.ovpn, or cannot be listed by us (then there probably is one that needs root) */
static int nc_vpn_has_profiles(void)
{
	DIR *d = opendir(netman_vpn_conf_dir);
	struct dirent *e;
	int found = 0;
	if (!d) return errno == EACCES;
	while (!found && (e = readdir(d))) { const char *dot = strrchr(e->d_name, '.'); found = dot && (!strcmp(dot, ".conf") || !strcmp(dot, ".ovpn") || !strcmp(dot, ".vpn")); }
	closedir(d);
	return found;
}

static int nc_enabled(const char *module)
{
	static const struct { const char *m; int k; } t[] = { { "wifi", NC_WIFI_ENABLED }, { "bluetooth", NC_BT_ENABLED }, { "net", NC_NET_ENABLED }, { "roaming", NC_ROAM_ENABLED }, { "vpn", NC_VPN_ENABLED }, { "firewall", NC_FW_ENABLED }, { "metrics", NC_METRICS_ENABLED }, { "bridge", NC_BRIDGE_ENABLED }, { "vlan", NC_VLAN_ENABLED }, { "route", NC_ROUTE_ENABLED }, { "link", NC_LINK_ENABLED }, { "dot1x", NC_DOT1X_ENABLED }, { "licence", NC_LICENCE_ENABLED }, { "keys", NC_KEYS_ENABLED }, { "tether", NC_TETHER_ENABLED }, { "wireguard", NC_WG_ENABLED }, { "nmapi", NC_NMAPI_ENABLED }, { "tor", NC_TOR_ENABLED }, { "ssh", NC_SSH_ENABLED }, { "mesh", NC_MESH_ENABLED }, { "bonding", NC_BOND_ENABLED }, { "tunnel", NC_TUN_ENABLED } };
	if (!module) return 1;
	if (!strcmp(module, "access"))   /* pseudo module: the Access tab (ssh, mesh, keys, licences) exists while any of them is on */
		return netman_config_bool(&nc_cfg, NC_SSH_ENABLED) || netman_config_bool(&nc_cfg, NC_MESH_ENABLED) || netman_config_bool(&nc_cfg, NC_LICENCE_ENABLED) || netman_config_bool(&nc_cfg, NC_KEYS_ENABLED);
	if (!strcmp(module, "links"))   /* pseudo module: the Links tab exists while any of the modules it shows is on */
		return netman_config_bool(&nc_cfg, NC_BRIDGE_ENABLED) || netman_config_bool(&nc_cfg, NC_VLAN_ENABLED) || netman_config_bool(&nc_cfg, NC_ROUTE_ENABLED) ||
		       netman_config_bool(&nc_cfg, NC_LINK_ENABLED) || netman_config_bool(&nc_cfg, NC_DOT1X_ENABLED) || netman_config_bool(&nc_cfg, NC_TETHER_ENABLED);
	for (unsigned i = 0; i < sizeof t / sizeof *t; i++) if (!strcmp(module, t[i].m)) return netman_config_bool(&nc_cfg, t[i].k);
	return 1;
}

/* ---- handlers: status / wifi / bt ---------------------------------------------------------------------------------- */

static int h_status(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n; (void)a;
	if (nc_enabled("net")) netman_print(stdout);
	if (nc_enabled("wifi")) netman_wifi_status();
	if (nc_enabled("bluetooth")) netman_bt_status();
	if (nc_enabled("vpn")) { puts("vpn"); netman_vpn_list(); }
	return 0;
}

static int h_version(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; puts("netman " NETMAN_VERSION); return 0; }

static int h_wifi_list(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; return netman_wifi_list(); }
static int h_wifi_scan(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; return netman_wifi_scan(); }
static int h_wifi_info(const nc_cmd *c, int n, char **a) { (void)c; return netman_wifi_info(n > 0 ? a[0] : NULL); }
static int h_wifi_connect(const nc_cmd *c, int n, char **a)
{
	if (n >= 1 && !strcmp(a[0], "--eap")) {   /* --eap SSID IDENTITY PASSWORD */
		if (n < 4) return nc_usage(c);
		return netman_wifi_connect_eap(a[1], a[2], a[3]);
	}
	if (n < 1) return nc_usage(c);
	return netman_wifi_connect(a[0], n > 1 ? a[1] : NULL);
}
static int h_wifi_disconnect(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; return netman_wifi_disconnect(); }
static int h_wifi_forget(const nc_cmd *c, int n, char **a) { return n < 1 ? nc_usage(c) : netman_wifi_forget(a[0]); }
static int h_wifi_wps(const nc_cmd *c, int n, char **a)
{
	if (n < 1) return nc_usage(c);
	if (!strcmp(a[0], "pbc")) return netman_wifi_wps_pbc();
	if (!strcmp(a[0], "pin")) return netman_wifi_wps_pin(n > 1 ? a[1] : NULL);
	if (!strcmp(a[0], "cancel")) return netman_wifi_wps_cancel();
	return nc_usage(c);
}
static int h_wifi_hotspot(const nc_cmd *c, int n, char **a)
{
	if (n >= 2 && !strcmp(a[0], "start")) return netman_wifi_hotspot_start(a[1], n > 2 ? a[2] : NULL);
	if (n >= 1 && !strcmp(a[0], "stop")) return netman_wifi_hotspot_stop();
	return nc_usage(c);
}
static int h_wifi_known(const nc_cmd *c, int n, char **a)
{
	if (n == 0) return netman_wifi_known();
	if (n == 3 && !strcmp(a[0], "autoconnect") && (!strcmp(a[2], "on") || !strcmp(a[2], "off"))) return netman_wifi_autoconnect(a[1], !strcmp(a[2], "on"));
	return nc_usage(c);
}

static int h_bt_list(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; return netman_bt_list(); }
static int h_bt_connected(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; return netman_bt_connected(); }
static int h_bt_scan(const nc_cmd *c, int n, char **a) { (void)c; return netman_bt_scan(n > 0 ? atoi(a[0]) : netman_config_int(&nc_cfg, NC_BT_SCAN_S)); }
static int h_bt_info(const nc_cmd *c, int n, char **a) { return n < 1 ? nc_usage(c) : netman_bt_info(a[0]); }
static int h_bt_agent(const nc_cmd *c, int n, char **a) { (void)c; return netman_bt_agent(n > 0 ? atoi(a[0]) : 0); }
static int h_bt_power(const nc_cmd *c, int n, char **a) { return n < 1 || (strcmp(a[0], "on") && strcmp(a[0], "off")) ? nc_usage(c) : netman_bt_power(!strcmp(a[0], "on")); }
static int h_bt_action(const nc_cmd *c, int n, char **a)
{
	const char *act = strrchr(c->name, ' ') + 1;
	int rc;
	if (n < 1) return nc_usage(c);
	rc = netman_bt_action(act, a[0]);
	return rc == 2 ? nc_usage(c) : rc;
}

/* ---- net / roam ---------------------------------------------------------------------------------------------------- */

static int nc_neterr(const char *what, int r)
{
	if (r >= 0) return 0;
	fprintf(stderr, "netman: %s: %s%s%s\n", what, strerror(-r), netman_error() && *netman_error() ? ": " : "", netman_error() ? netman_error() : "");
	return 1;
}
static void nc_if_show(const netman_if *x, const netman_ifstat *st)
{
	char r[32], t[32], sp[32];
	printf("%-12s %-4s %-10s %02x:%02x:%02x:%02x:%02x:%02x mtu %d\n", x->name, x->up ? "UP" : "DOWN", x->carrier ? "carrier" : "no-carrier", x->mac[0], x->mac[1], x->mac[2], x->mac[3], x->mac[4], x->mac[5], x->mtu);
	for (int j = 0; j < x->naddr; j++) printf("  addr  %s\n", x->addr[j]);
	if (*x->gw4) printf("  gw    %s\n", x->gw4);
	if (*x->gw6) printf("  gw    %s\n", x->gw6);
	for (int j = 0; j < x->nroute; j++) printf("  route %s\n", x->route[j]);
	if (st) {
		netman_metrics_fmt_rate(r, sizeof r, st->rx_bps); netman_metrics_fmt_rate(t, sizeof t, st->tx_bps);
		if (st->speed_mbps > 0) snprintf(sp, sizeof sp, "%d Mb/s", st->speed_mbps); else snprintf(sp, sizeof sp, "unknown");
		printf("  speed %s\n  rate  rx %s  tx %s\n", sp, r, t);
	}
}
static int h_net_list(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; netman_print(stdout); return 0; }
static int h_net_show(const nc_cmd *c, int n, char **a)
{
	netman_if x; netman_metrics m; const netman_ifstat *st;
	int r;
	if (n < 1) return nc_usage(c);
	if ((r = netman_find(a[0], &x)) < 0) return nc_neterr(a[0], r);
	memset(&m, 0, sizeof m);
	netman_metrics_poll(&m, 0); usleep(300000); netman_metrics_poll(&m, 300);
	st = netman_metrics_find(&m, a[0]);
	nc_if_show(&x, st);
	return 0;
}
static int h_net_up(const nc_cmd *c, int n, char **a) { return n < 1 ? nc_usage(c) : nc_neterr("up", netman_link_set(a[0], 1)); }
static int h_net_down(const nc_cmd *c, int n, char **a) { return n < 1 ? nc_usage(c) : nc_neterr("down", netman_link_set(a[0], 0)); }
static int h_net_set(const nc_cmd *c, int n, char **a)   /* IFACE ADDR/LEN [GATEWAY] */
{
	int r;
	if (n < 2) return nc_usage(c);
	if ((r = netman_addr_add(a[0], a[1])) < 0) return nc_neterr("addr", r);
	if (n > 2 && (r = netman_route_add(a[0], "default", a[2], netman_metric(a[0]))) < 0) return nc_neterr("route", r);
	return 0;
}
static int nc_dhcp_off(void) { if (netman_config_bool(&nc_cfg, NC_NET_DHCP)) return 0; fputs("netman: the DHCP client is disabled in config (net.dhcp = no)\n", stderr); return 1; }
static int h_net_dhcp(const nc_cmd *c, int n, char **a)
{
	netman_lease l; int r;
	if (n < 1) return nc_usage(c);
	if (nc_dhcp_off()) return 3;
	if ((r = netman_dhcp_acquire(a[0], netman_dhcp_timeout_ms, &l)) < 0) return nc_neterr("dhcp", r);
	if ((r = netman_lease_apply(&l)) < 0) return nc_neterr("apply lease", r);
	netman_lease_print(stdout, &l);
	return 0;
}
static int h_net_dns(const nc_cmd *c, int n, char **a)   /* IFACE NS... | IFACE clear */
{
	if (n < 2) return nc_usage(c);
	if (!strcmp(a[1], "clear")) return nc_neterr("dns", netman_dns_clear(a[0]));
	return nc_neterr("dns", netman_dns_set(a[0], (const char **)a + 1, n - 1, NULL));
}
static int h_prof_list(const nc_cmd *c, int n, char **a)
{
	char names[32][64]; int k = netman_profile_list(names, 32);
	(void)c; (void)n; (void)a;
	for (int i = 0; i < k; i++) {
		netman_profile p;
		if (netman_profile_load(names[i], &p) == 0) printf("%-16s %-8s %-6s %s prio %d%s\n", p.name, p.iface, p.dhcp ? "dhcp" : "static", p.dhcp ? "" : p.addr, p.priority, p.autoconnect ? " auto" : "");
	}
	return 0;
}
static int h_prof_save(const nc_cmd *c, int n, char **a)   /* NAME IFACE dhcp|ADDR/LEN [GATEWAY [DNS...]] */
{
	netman_profile p;
	if (n < 3) return nc_usage(c);
	memset(&p, 0, sizeof p);
	snprintf(p.name, sizeof p.name, "%s", a[0]); snprintf(p.iface, sizeof p.iface, "%s", a[1]);
	if (!strcmp(a[2], "dhcp")) p.dhcp = 1;
	else { snprintf(p.addr, sizeof p.addr, "%s", a[2]); if (n > 3) snprintf(p.gateway, sizeof p.gateway, "%s", a[3]); }
	for (int i = 4; i < n && p.ndns < 3; i++) snprintf(p.dns[p.ndns++], sizeof p.dns[0], "%s", a[i]);
	p.autoconnect = 1;
	return nc_neterr("profile", netman_profile_save(&p));
}
static int h_prof_apply(const nc_cmd *c, int n, char **a)
{
	netman_profile p; netman_lease l; int r;
	if (n < 1) return nc_usage(c);
	if ((r = netman_profile_load(a[0], &p)) < 0) return nc_neterr(a[0], r);
	if (p.dhcp && nc_dhcp_off()) return 3;
	return nc_neterr("apply", netman_profile_apply(&p, &l));
}
static int h_roam_status(const nc_cmd *c, int n, char **a)
{
	netman_if t[NETMAN_MAXIF]; int k = netman_list(t, NETMAN_MAXIF);
	(void)c; (void)n; (void)a;
	printf("probe     %s\n", *netman_probe_host ? netman_probe_host : "off");
	printf("threshold %d\n", netman_config_int(&nc_cfg, NC_ROAM_SCORE));
	for (int i = 0; i < k; i++) {
		if (!t[i].up || !strcmp(t[i].name, "lo")) continue;
		printf("%-12s score %3d  %s\n", t[i].name, netman_score_iface(t[i].name, -1), netman_is_wifi(t[i].name) ? "wifi" : "wired");
	}
	return 0;
}
static int h_roam_prefer(const nc_cmd *c, int n, char **a)   /* PROFILE PRIORITY */
{
	netman_profile p; int r;
	if (n < 2) return nc_usage(c);
	if ((r = netman_profile_load(a[0], &p)) < 0) return nc_neterr(a[0], r);
	p.priority = atoi(a[1]);
	return nc_neterr("prefer", netman_profile_save(&p));
}

/* ---- vpn ----------------------------------------------------------------------------------------------------------- */

static void nc_tor_cfg(netman_tor_cfg *o)
{
	const netman_config *c = &nc_cfg;
	netman_tor_defaults(o);
	snprintf(o->mode, sizeof o->mode, "%s", netman_config_str(c, NC_TOR_MODE)); snprintf(o->dir, sizeof o->dir, "%s", netman_config_str(c, NC_TOR_DIR));
	snprintf(o->persist, sizeof o->persist, "%s", netman_config_str(c, NC_TOR_PROFILE)); snprintf(o->tor_user, sizeof o->tor_user, "%s", netman_config_str(c, NC_TOR_USER));
	snprintf(o->route_uids, sizeof o->route_uids, "%s", netman_config_str(c, NC_TOR_UIDS)); snprintf(o->route_ifaces, sizeof o->route_ifaces, "%s", netman_config_str(c, NC_TOR_IFACES));
	snprintf(o->obfs4_bin, sizeof o->obfs4_bin, "%s", netman_config_str(c, NC_TOR_OBFS4)); snprintf(o->snowflake_bin, sizeof o->snowflake_bin, "%s", netman_config_str(c, NC_TOR_SNOW));
	o->socks_port = netman_config_int(c, NC_TOR_SOCKS); o->trans_port = netman_config_int(c, NC_TOR_TRANS); o->dns_port = netman_config_int(c, NC_TOR_DNS); o->control_port = netman_config_int(c, NC_TOR_CONTROL);
	o->out = stdout; o->err = stderr;
}
static int h_tor(const nc_cmd *c, int n, char **a)   /* "tor bridge add X" -> {bridge, add, X} */
{
	netman_tor_cfg o; char *av[24]; int k = 0;
	if (!nc_enabled("tor")) { fputs("netman: tor is disabled in config (netman config toggle tor.enabled)\n", stderr); return 3; }
	nc_tor_cfg(&o);
	av[k++] = (char *)(strchr(c->name, ' ') + 1);
	for (int i = 0; i < n && k < 22; i++) av[k++] = a[i];
	av[k] = NULL;
	return netman_tor_main(&o, k, av);
}

/* ssh / mesh / bond / tunnel: the mods own all logic; "ssh up X" -> {up, X}. Disabled in config = refuse with the hint. */
static int nc_modoff(const char *m)
{
	if (nc_enabled(m)) return 0;
	fprintf(stderr, "netman: %s is disabled in config (netman config toggle %s.enabled)\n", !strcmp(m, "bonding") ? "bond" : m, m);
	return 1;
}
static int nc_modargv(const nc_cmd *c, int n, char **a, char **av)
{
	int k = 0;
	av[k++] = (char *)(strchr(c->name, ' ') + 1);
	for (int i = 0; i < n && k < 30; i++) av[k++] = a[i];
	av[k] = NULL;
	return k;
}
static void nc_ssh_cfg(netman_ssh_cfg *o)
{
	netman_ssh_cfg_defaults(o);
	snprintf(o->dir, sizeof o->dir, "%s", netman_config_str(&nc_cfg, NC_SSH_DIR));
	snprintf(o->state, sizeof o->state, "%s", netman_config_str(&nc_cfg, NC_SSH_STATE));
	snprintf(o->known, sizeof o->known, "%s", netman_config_str(&nc_cfg, NC_SSH_KNOWN));
	if (*netman_config_str(&nc_cfg, NC_SSH_BIN)) snprintf(o->bin, sizeof o->bin, "%s", netman_config_str(&nc_cfg, NC_SSH_BIN));
	if (*netman_config_str(&nc_cfg, NC_SSH_KEYSCAN)) snprintf(o->keyscan, sizeof o->keyscan, "%s", netman_config_str(&nc_cfg, NC_SSH_KEYSCAN));
	if (*netman_config_str(&nc_cfg, NC_SSH_KEYGEN)) snprintf(o->keygen, sizeof o->keygen, "%s", netman_config_str(&nc_cfg, NC_SSH_KEYGEN));
}
static void nc_mod_globals(void)   /* the mods that keep their paths in globals; empty bin keys keep the mod's default (PATH lookup) */
{
	netman_mesh_dir = netman_config_str(&nc_cfg, NC_MESH_DIR); netman_tunnel_dir = netman_config_str(&nc_cfg, NC_TUN_DIR);
	if (*netman_config_str(&nc_cfg, NC_MESH_IP)) netman_mesh_ip = netman_config_str(&nc_cfg, NC_MESH_IP);
	if (*netman_config_str(&nc_cfg, NC_MESH_BATCTL)) netman_mesh_batctl = netman_config_str(&nc_cfg, NC_MESH_BATCTL);
	if (*netman_config_str(&nc_cfg, NC_TUN_IP)) netman_tunnel_ip = netman_config_str(&nc_cfg, NC_TUN_IP);
}
static int h_ssh(const nc_cmd *c, int n, char **a)
{
	netman_ssh_cfg o; char *av[32]; int k;
	if (nc_modoff("ssh")) return 3;
	nc_ssh_cfg(&o);
	k = nc_modargv(c, n, a, av);
	return netman_ssh_main(&o, stdout, stderr, k, av);
}
static int h_mesh(const nc_cmd *c, int n, char **a)
{
	char *av[32]; int k;
	if (nc_modoff("mesh")) return 3;
	nc_mod_globals();
	k = nc_modargv(c, n, a, av);
	return netman_mesh_main(stdout, stderr, k, av);
}
static int h_bond(const nc_cmd *c, int n, char **a)
{
	char *av[32]; int k;
	if (nc_modoff("bonding")) return 3;
	k = nc_modargv(c, n, a, av);
	return netman_bond_main(stdout, stderr, k, av);
}
static int h_tunnel(const nc_cmd *c, int n, char **a)
{
	char *av[32]; int k;
	if (nc_modoff("tunnel")) return 3;
	nc_mod_globals();
	k = nc_modargv(c, n, a, av);
	return netman_tunnel_main(stdout, stderr, k, av);
}

static int h_vpn(const nc_cmd *c, int n, char **a)   /* the library's own front end: "vpn up X" -> {vpn, up, X} */
{
	char *av[40]; int k = 0;
	const char *sub = strchr(c->name, ' ') + 1;
	if (n > 36) n = 36;
	av[k++] = "vpn"; av[k++] = (char *)sub;
	for (int i = 0; i < n; i++) av[k++] = a[i];
	av[k] = NULL;
	if (!strcmp(sub, "up") && n >= 1 && !nc_enabled("wireguard") && netman_vpn_type(a[0]) == NETMAN_VPN_WG) { fputs("netman: WireGuard is disabled in config (netman config toggle wireguard.enabled)\n", stderr); return 3; }
	if (!strcmp(sub, "up") && n >= 1 && netman_config_bool(&nc_cfg, NC_VPN_KILLSWITCH)) {
		int rc = netman_vpn_cmd(k, av);
		return rc ? rc : netman_vpn_killswitch(a[0], 1);
	}
	return netman_vpn_cmd(k, av);
}

/* ---- firewall ------------------------------------------------------------------------------------------------------ */

static int nc_fw_build(nmfw_cfg *f, const char *preset)
{
	netman_if t[NETMAN_MAXIF]; int k;
	nmfw_cfg_init(f);
	if (nmfw_preset(f, preset && *preset ? preset : netman_config_str(&nc_cfg, NC_FW_PRESET))) { fprintf(stderr, "netman: %s\n", nmfw_error()); return 1; }
	k = netman_list(t, NETMAN_MAXIF);
	for (int i = 0; i < k; i++) if (strcmp(t[i].name, "lo")) nmfw_set_zone(f, t[i].name, netman_config_str(&nc_cfg, NC_FW_ZONE));
	return 0;
}
static int nc_fw_off(void) { if (netman_config_bool(&nc_cfg, NC_FW_ENABLED)) return 0; fputs("netman: firewall changes are disabled in config (netman config set firewall.enabled yes)\n", stderr); return 3; }
static int h_fw_plan(const nc_cmd *c, int n, char **a)
{
	static char buf[65536]; nmfw_cfg f;
	(void)c;
	if (nc_fw_build(&f, n > 0 ? a[0] : NULL)) return 1;
	if (nmfw_plan(&f, buf, sizeof buf) < 0) { fprintf(stderr, "netman: %s\n", nmfw_error()); return 1; }
	fputs(buf, stdout);
	return 0;
}
static int h_fw_show(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n; (void)a;
	return system("nft list ruleset 2>&1 | sed -n '/netman/,$p' | head -200") ? 1 : 0;
}
static int h_fw_apply(const nc_cmd *c, int n, char **a)
{
	nmfw_cfg f; int rc, cs = netman_config_int(&nc_cfg, NC_FW_CONFIRM);
	(void)c;
	if (nc_fw_off()) return 3;
	if (nc_fw_build(&f, n > 0 ? a[0] : NULL)) return 1;
	rc = nmfw_apply(&f, cs);
	if (rc) fprintf(stderr, "netman: %s\n", nmfw_error());
	else if (cs > 0) printf("applied; run `netman fw confirm` within %d s or it rolls back\n", cs);
	return rc ? 1 : 0;
}
static int h_fw_diff(const nc_cmd *c, int n, char **a)
{
	static char buf[65536]; nmfw_cfg f;
	(void)c;
	if (nc_fw_build(&f, n > 0 ? a[0] : NULL)) return 1;
	if (nmfw_diff(&f, buf, sizeof buf) < 0) { fprintf(stderr, "netman: %s\n", nmfw_error()); return 1; }
	fputs(buf, stdout);
	return 0;
}
static int h_fw_confirm(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; if (nc_fw_off()) return 3; if (nmfw_confirm()) { fprintf(stderr, "netman: %s\n", nmfw_error()); return 1; } return 0; }
static int h_fw_rollback(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; if (nc_fw_off()) return 3; if (nmfw_rollback()) { fprintf(stderr, "netman: %s\n", nmfw_error()); return 1; } return 0; }

/* ---- metrics ------------------------------------------------------------------------------------------------------- */

static void nc_metrics_table(const netman_metrics *m)
{
	printf("%-12s %-8s %10s %10s %12s %12s\n", "iface", "state", "rx/s", "tx/s", "rx total", "tx total");
	for (int i = 0; i < m->n; i++) {
		const netman_ifstat *s = &m->s[i];
		char a[32], b[32], c[32], d[32];
		netman_metrics_fmt_rate(a, sizeof a, s->rx_bps); netman_metrics_fmt_rate(b, sizeof b, s->tx_bps);
		netman_metrics_fmt_bytes(c, sizeof c, s->rx_bytes); netman_metrics_fmt_bytes(d, sizeof d, s->tx_bytes);
		printf("%-12s %-8s %10s %10s %12s %12s\n", s->name, s->oper, a, b, c, d);
	}
}
static int h_metrics_show(const nc_cmd *c, int n, char **a)
{
	netman_metrics m; (void)c; (void)n; (void)a;
	memset(&m, 0, sizeof m);
	netman_metrics_poll(&m, 0); usleep(500000); netman_metrics_poll(&m, 500);
	nc_metrics_table(&m);
	return 0;
}
static int h_metrics_record(const nc_cmd *c, int n, char **a)
{
	netman_metrics m; int k;
	(void)c; (void)n; (void)a;
	memset(&m, 0, sizeof m);
	netman_metrics_poll(&m, 0); usleep(500000); netman_metrics_poll(&m, 500);
	k = netman_metrics_record(&m, (long)time(NULL));
	if (k < 0) { fprintf(stderr, "netman: cannot write %s: %s\n", netman_metrics_dir, strerror(errno)); return 1; }
	printf("recorded %d interfaces to %s\n", k, netman_metrics_dir);
	return 0;
}
static int h_metrics_watch(const nc_cmd *c, int n, char **a)   /* [COUNT]: none = until ^C */
{
	netman_metrics m; int cnt = n > 0 ? atoi(a[0]) : 0, iv = netman_config_int(&nc_cfg, NC_METRICS_INTERVAL);
	(void)c;
	memset(&m, 0, sizeof m);
	netman_metrics_poll(&m, 0);
	for (int i = 0; !cnt || i < cnt; i++) {
		sleep((unsigned)iv);
		netman_metrics_poll(&m, (long)(i + 1) * iv * 1000);
		nc_metrics_table(&m);
		fflush(stdout);
	}
	return 0;
}

/* ---- link modules: bridge, vlan, route, link, dot1x, tether (+ bonding) share one profile store (NAME.ent, src/mods/netlink.c) ---- */
/* the module (config section) that owns a profile kind */
static const char *nc_kind_module(const char *k)
{
	static const struct { const char *kind, *mod; } t[] = {
		{ "bond", "bonding" }, { "team", "bonding" }, { "bridge", "bridge" },
		{ "vlan", "vlan" }, { "macvlan", "vlan" }, { "ipvlan", "vlan" }, { "veth", "vlan" }, { "dummy", "vlan" },
		{ "route", "route" }, { "rule", "route" }, { "ecmp", "route" }, { "link", "link" }, { "ipv6", "link" }, { "wol", "link" },
		{ "dot1x", "dot1x" }, { "tether", "tether" } };
	for (unsigned i = 0; i < sizeof t / sizeof *t; i++) if (!strcmp(k, t[i].kind)) return t[i].mod;
	return NULL;
}
static int nc_kind_ok(const char *kind) { const char *m = nc_kind_module(kind); return !m || nc_enabled(m); }
static int nc_mod_off(const char *m)
{
	if (!m || nc_enabled(m)) return 0;
	fprintf(stderr, "netman: %s is disabled in config (netman config toggle %s.enabled)\n", m, m);
	return 3;
}
static int nc_ent_err(int r) { if (r >= 0) return 0; fprintf(stderr, "netman: %s\n", r == -22 && *netman_nl_error() ? netman_nl_error() : *netman_nl_error() ? netman_nl_error() : strerror(-r)); return 1; }
/* a row of the module group MOD (NULL = the old all-in-one `ent` group, which accepts every kind) must match the profile's kind */
static int nc_mod_match(const nc_cmd *c, const netman_ent *e)
{
	const char *m = nc_kind_module(e->kind);
	if (!strncmp(c->name, "ent ", 4)) return 0;
	if (m && !strcmp(m, c->module)) return 0;
	fprintf(stderr, "netman: %s is a %s profile (netman %s ...)\n", e->name, e->kind, m ? m : "ent");
	return 1;
}
static int h_ent_list(const nc_cmd *c, int n, char **a)
{
	char names[64][64]; int k = netman_nl_list(names, 64);
	(void)n; (void)a;
	for (int i = 0; i < k; i++) {
		netman_ent e;
		if (netman_nl_load(names[i], &e) == 0) { if (!strncmp(c->name, "ent ", 4) || !strcmp(nc_kind_module(e.kind) ? nc_kind_module(e.kind) : "", c->module)) printf("%-20s %s\n", names[i], e.kind); }
		else if (!strncmp(c->name, "ent ", 4)) printf("%-20s (invalid: %s)\n", names[i], netman_nl_error());
	}
	return 0;
}
static int h_ent_show(const nc_cmd *c, int n, char **a)
{
	netman_ent e; (void)n;
	if (nc_ent_err(netman_nl_load(a[0], &e))) return 1;
	if (nc_mod_match(c, &e)) return 1;
	return nc_ent_err(netman_nl_show(&e, stdout));
}
static int h_ent_add(const nc_cmd *c, int n, char **a)
{
	netman_ent e; (void)n;
	if (nc_ent_err(netman_nl_load(a[0], &e))) return 1;
	if (nc_mod_match(c, &e)) return 1;
	if (nc_mod_off(nc_kind_module(e.kind))) return 3;
	return nc_ent_err(netman_nl_add(&e));
}
static int h_ent_del(const nc_cmd *c, int n, char **a)
{
	netman_ent e; (void)n;
	if (nc_ent_err(netman_nl_load(a[0], &e))) return 1;
	if (nc_mod_match(c, &e)) return 1;
	if (nc_mod_off(nc_kind_module(e.kind))) return 3;
	return nc_ent_err(netman_nl_del(&e));
}
/* ent save NAME KIND [KEY=VALUE...]   |   MODULE save NAME [KIND] [KEY=VALUE...]  (KIND defaults to the module's own kind) */
static int h_ent_save(const nc_cmd *c, int n, char **a)
{
	char text[8192] = ""; netman_ent e; const char *kind; int first = 2;
	if (!strncmp(c->name, "ent ", 4) && n < 2) return nc_usage(c);
	if (!strncmp(c->name, "ent ", 4)) kind = a[1];
	else if (n > 1 && !strchr(a[1], '=')) kind = a[1];
	else { kind = c->module; first = 1; }
	if (strncmp(c->name, "ent ", 4) && nc_kind_module(kind) && strcmp(nc_kind_module(kind), c->module)) { fprintf(stderr, "netman: kind %s belongs to `netman %s`\n", kind, nc_kind_module(kind)); return 2; }
	snprintf(text, sizeof text, "name=%s\nkind=%s\n", a[0], kind);
	for (int i = first; i < n; i++) { strncat(text, a[i], sizeof text - strlen(text) - 2); strcat(text, "\n"); }
	if (nc_ent_err(netman_nl_parse(text, &e))) return 1;
	return nc_ent_err(netman_nl_save(&e));
}
static int h_ent_apply(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n; (void)a;
	netman_nl_kind_ok = nc_kind_ok;   /* profiles of a module that is switched off are skipped */
	return netman_nl_apply_all() ? 1 : 0;
}
static volatile sig_atomic_t nc_ent_stop;
static void nc_ent_sig(int s) { (void)s; nc_ent_stop = 1; }
static int h_ent_ecmp(const nc_cmd *c, int n, char **a)   /* foreground failover loop; the daemon can call the same */
{
	netman_ent e; int ms = netman_config_int(&nc_cfg, NC_NL_PROBE_MS); (void)c; (void)n;
	if (nc_mod_off("route")) return 3;
	if (nc_ent_err(netman_nl_load(a[0], &e))) return 1;
	if (strcmp(e.kind, "ecmp")) { fputs("netman: not an ecmp profile\n", stderr); return 1; }
	signal(SIGINT, nc_ent_sig); signal(SIGTERM, nc_ent_sig);
	return nc_ent_err(netman_nl_ecmp_run(&e, ms, &nc_ent_stop));
}
static int h_ent_tether(const nc_cmd *c, int n, char **a)
{
	netman_nl_tether_dev d[16]; int k = netman_nl_tether_detect(d, 16);
	(void)c; (void)n; (void)a;
	if (k <= 0) { puts("no USB or Bluetooth tethering device found"); return k < 0 ? 1 : 0; }
	for (int i = 0; i < k; i++) printf("%-10s %-4s %s\n", d[i].ifn, d[i].kind, d[i].driver);
	return 0;
}
static int h_wol(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n;
	return nc_ent_err(netman_nl_wol_send(a[0], a[1]));
}
static int h_lic_status(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n; (void)a;
	return netman_lic_status(stdout) > 0 ? 1 : 0;      /* exit 1 when anything is expiring/expired: usable in cron */
}
static int h_keys_status(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n; (void)a;
	return netman_keys_status(stdout) > 0 ? 1 : 0;      /* exit 1 when any key, certificate or licence is expiring, expired or weak: usable in cron */
}
static int h_lic_renew(const nc_cmd *c, int n, char **a)
{
	(void)c; (void)n;
	return nc_ent_err(netman_lic_renew(a[0]));
}
static int h_key_rotate(const nc_cmd *c, int n, char **a)
{
	char pub[45]; (void)c; (void)n;
	if (nc_ent_err(netman_key_rotate(a[0], pub))) return 1;
	printf("%s\n", pub);                              /* new public key: hand it to the peer */
	return 0;
}
static int h_key_show(const nc_cmd *c, int n, char **a)
{
	char pub[45]; (void)c; (void)n;
	if (nc_ent_err(netman_key_show(a[0], pub))) return 1;
	printf("%s\n", pub);
	return 0;
}

/* ---- wireguard (wireguard.c): keys, live peers --------------------------------------------------------------------- */

static int nc_wg_off(void) { if (nc_enabled("wireguard")) return 0; fputs("netman: wireguard is disabled in config (netman config toggle wireguard.enabled)\n", stderr); return 3; }
static int nc_wg_err(const char *what, int r)
{
	if (r >= 0) return 0;
	fprintf(stderr, "netman: wg %s: %s\n", what, r == -ENOENT ? "no such peer on that interface" : r == -ENODEV ? "no such interface" : r == -EPERM || r == -EACCES ? "not permitted (needs root)" : strerror(-r));
	return r == -ENOENT || r == -ENODEV ? 1 : r == -EPERM || r == -EACCES ? 4 : 1;
}
static int nc_wg_key(const char *s, unsigned char out[32])
{
	if (netman_vpn_b64_decode32(s, out)) { fputs("netman: not a WireGuard key (44 characters of base64)\n", stderr); return -1; }
	return 0;
}
static int nc_wg_iface(const char *s)
{
	if (netman_vpn_valid_name(s, 15)) return 0;
	fprintf(stderr, "netman: bad interface name %s\n", s);
	return -1;
}
static int h_wg_genkey(const nc_cmd *c, int n, char **a) { char *av[] = { "vpn", "genkey", NULL }; (void)c; (void)n; (void)a; return netman_vpn_cmd(2, av); }
static int h_wg_pubkey(const nc_cmd *c, int n, char **a) { char *av[] = { "vpn", "pubkey", NULL }; (void)c; (void)n; (void)a; return netman_vpn_cmd(2, av); }   /* private key on stdin, like `wg pubkey` */
static int h_wg_genpsk(const nc_cmd *c, int n, char **a)
{
	unsigned char k[32]; char b[45]; (void)c; (void)n; (void)a;
	if (getrandom(k, sizeof k, 0) != (ssize_t)sizeof k) { fputs("netman: no randomness available\n", stderr); return 1; }
	netman_vpn_b64_encode32(k, b); puts(b);
	explicit_bzero(k, sizeof k); explicit_bzero(b, sizeof b);
	return 0;
}
static void nc_wg_show_one(const char *ifn)
{
	netman_wg_peerinfo *pi; size_t np; netman_wg_stat st; char b[160], hs[48], rx[32], tx[32], ep[96];
	if (netman_wg_stats(ifn, &st) || netman_wg_peers(ifn, &pi, &np)) { printf("interface: %s (cannot read it: not a wireguard interface, or not root)\n", ifn); return; }
	printf("interface: %s\n  listening port: %d\n", ifn, st.listen_port);
	if (st.fwmark) printf("  fwmark: 0x%x\n", st.fwmark);
	for (size_t i = 0; i < np; i++) {
		char key[45];
		netman_vpn_b64_encode32(pi[i].pub, key);
		netman_vpn__hs_text(pi[i].last_handshake, hs, sizeof hs); netman_vpn__hbytes(pi[i].rx, rx, sizeof rx); netman_vpn__hbytes(pi[i].tx, tx, sizeof tx);
		printf("\npeer: %s\n  endpoint: %s\n  allowed ips:", key, pi[i].has_ep ? netman_wg_ep_str(&pi[i].ep, ep, sizeof ep) : "(none)");
		for (size_t j = 0; j < pi[i].nallowed; j++) printf("%s %s/%d", j ? "," : "", netman_vpn__ip_str(&pi[i].allowed[j], b, sizeof b), pi[i].allowed[j].prefix);
		if (!pi[i].nallowed) fputs(" (none)", stdout);
		printf("\n  latest handshake: %s\n  transfer: %s received, %s sent\n", hs, rx, tx);
		if (pi[i].keepalive) printf("  persistent keepalive: every %d seconds\n", pi[i].keepalive);
	}
	netman_wg_peers_free(pi, np);
}
static int h_wg_show(const nc_cmd *c, int n, char **a)
{
	(void)c;
	if (nc_wg_off()) return 3;
	if (n >= 1) { if (nc_wg_iface(a[0])) return 2; nc_wg_show_one(a[0]); return 0; }
	{   /* every wireguard profile that is up */
		DIR *d = opendir(netman_vpn_conf_dir); struct dirent *e; int any = 0;
		while (d && (e = readdir(d))) {
			char nm[64]; char *dot = strrchr(e->d_name, '.');
			if (!dot || strcmp(dot, ".conf") || (size_t)(dot - e->d_name) >= sizeof nm) continue;
			memcpy(nm, e->d_name, (size_t)(dot - e->d_name)); nm[dot - e->d_name] = 0;
			if (if_nametoindex(nm) && netman_wg_is_link(nm)) { if (any++) putchar('\n'); nc_wg_show_one(nm); }
		}
		if (d) closedir(d);
		if (!any) puts("no WireGuard interface is up (netman vpn up NAME, or give an interface: netman wg show IF)");
	}
	return 0;
}
static int h_wg_peer_add(const nc_cmd *c, int n, char **a)   /* wg peer add IF PUBKEY [allowed=IP,..] [endpoint=H:P] [keepalive=S] [psk-file=F] */
{
	netman_wg_peer p; netman_vpn_ip *al = NULL; size_t nal = 0; int r, rc;
	if (nc_wg_off()) return 3;
	if (n < 2) return nc_usage(c);
	memset(&p, 0, sizeof p);
	if (nc_wg_iface(a[0]) || nc_wg_key(a[1], p.pub)) return 2;
	for (int i = 2; i < n; i++) {
		char *v = strchr(a[i], '=');
		if (!v) { fprintf(stderr, "netman: expected KEY=VALUE, got '%s'\n", a[i]); free(al); return 2; }
		*v++ = 0;
		if (!strcmp(a[i], "endpoint")) { if (netman_wg_resolve(v, &p.ep)) { fprintf(stderr, "netman: cannot resolve endpoint '%s' (host:port or [v6]:port)\n", v); free(al); return 2; } p.has_ep = 1; }
		else if (!strcmp(a[i], "keepalive")) { char *e; long k = strtol(v, &e, 10); if (!*v || *e || k < 0 || k > 65535) { fputs("netman: keepalive is 0-65535 seconds\n", stderr); free(al); return 2; } p.keepalive = (int)k; }
		else if (!strcmp(a[i], "allowed")) {
			char *sp = v, *it;
			while ((it = netman_vpn__tok(&sp))) {
				netman_vpn_ip ip, *na;
				if (!*it) continue;
				if (netman_vpn__ip_parse(it, &ip)) { fprintf(stderr, "netman: bad allowed ip '%s'\n", it); free(al); return 2; }
				netman_vpn__ip_mask(&ip);
				na = realloc(al, (nal + 1) * sizeof *na); if (!na) { free(al); return 1; }
				al = na; al[nal++] = ip;
			}
		}
		else if (!strcmp(a[i], "psk-file")) {
			size_t l = 0; char *t = netman_vpn__slurp(v, &l, 256, 1);
			if (!t) { fprintf(stderr, "netman: %s: %s (must be yours or root's, not group/world writable)\n", v, strerror(errno)); free(al); return 1; }
			t[strcspn(t, "\r\n")] = 0;
			r = netman_vpn_b64_decode32(t, p.psk); explicit_bzero(t, l); free(t);
			if (r) { fputs("netman: psk-file does not hold a 44 character base64 key\n", stderr); free(al); return 2; }
			p.has_psk = 1;
		}
		else { fprintf(stderr, "netman: unknown option '%s' (allowed, endpoint, keepalive, psk-file)\n", a[i]); free(al); return 2; }
	}
	p.allowed = al; p.nallowed = nal;
	r = netman_wg_peer_add(a[0], &p);
	explicit_bzero(p.psk, sizeof p.psk); free(al);
	rc = nc_wg_err("peer add", r);
	if (!rc) printf("%s: peer %.8s... set (routes for its allowed ips are not touched)\n", a[0], a[1]);
	return rc;
}
static int h_wg_peer_del(const nc_cmd *c, int n, char **a)
{
	unsigned char k[32]; int rc;
	if (nc_wg_off()) return 3;
	if (n < 2) return nc_usage(c);
	if (nc_wg_iface(a[0]) || nc_wg_key(a[1], k)) return 2;
	rc = nc_wg_err("peer del", netman_wg_peer_del(a[0], k));
	if (!rc) printf("%s: peer %.8s... removed\n", a[0], a[1]);
	return rc;
}
static int h_wg_peer_endpoint(const nc_cmd *c, int n, char **a)
{
	unsigned char k[32]; netman_wg_ep e; int rc;
	if (nc_wg_off()) return 3;
	if (n < 3) return nc_usage(c);
	if (nc_wg_iface(a[0]) || nc_wg_key(a[1], k)) return 2;
	if (netman_wg_resolve(a[2], &e)) { fprintf(stderr, "netman: cannot resolve endpoint '%s' (host:port or [v6]:port)\n", a[2]); return 2; }
	rc = nc_wg_err("peer endpoint", netman_wg_peer_endpoint(a[0], k, &e));
	if (!rc) printf("%s: peer %.8s... now at %s\n", a[0], a[1], a[2]);
	return rc;
}

/* ---- config -------------------------------------------------------------------------------------------------------- */

static int h_cfg_show(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; netman_config_show(&nc_cfg, stdout); return 0; }
static int h_cfg_example(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; netman_config_example(stdout); return 0; }
static int h_cfg_check(const nc_cmd *c, int n, char **a)
{
	netman_config t; char err[512];
	(void)c; (void)n; (void)a;
	if (netman_config_load(&t, err, sizeof err)) { fprintf(stderr, "%s\n", err); return 1; }
	puts("config ok");
	return 0;
}
static const char *nc_cfg_path(char *buf, size_t n)
{
	const char *e = getenv("NETMAN_CONFIG");
	if (e && *e) { snprintf(buf, n, "%s", e); return buf; }
	return netman_config_user_path(buf, n);
}
static int h_cfg_set(const nc_cmd *c, int n, char **a)
{
	char path[512], err[512];
	if (n < 2) return nc_usage(c);
	if (netman_config_set_file(nc_cfg_path(path, sizeof path), a[0], a[1], err, sizeof err)) { fprintf(stderr, "%s\n", err); return 1; }
	printf("%s = %s  (%s)\n", a[0], a[1], path);
	return 0;
}
static int h_cfg_toggle(const nc_cmd *c, int n, char **a)
{
	char path[512], err[512];
	if (n < 1) return nc_usage(c);
	if (netman_config_toggle_file(nc_cfg_path(path, sizeof path), a[0], err, sizeof err)) { fprintf(stderr, "%s\n", err); return 1; }
	printf("%s toggled  (%s)\n", a[0], path);
	return 0;
}
/* ---- settings (the schema in settings.c: list/get/set/toggle/reset/check, the JSON API, the dmenu helpers) ------------------------ */

static int nc_flag(int *n, char **a, const char *flag)   /* remove FLAG from a[0..n) if present */
{
	for (int i = 0; i < *n; i++) if (!strcmp(a[i], flag)) { memmove(a + i, a + i + 1, (size_t)(*n - i - 1) * sizeof *a); (*n)--; return 1; }
	return 0;
}
static int nc_set_rc(int rc, const char *err) { if (rc) fprintf(stderr, "netman: %s\n", err); return rc ? 1 : 0; }
static int h_set_list(const nc_cmd *c, int n, char **a)
{
	int all = nc_flag(&n, a, "--all");
	if (n > 1) return nc_usage(c);
	if (nset_list(&nc_cfg, stdout, n ? a[0] : NULL, all)) { fprintf(stderr, "netman: no settings in '%s' (netman settings list --all)\n", n ? a[0] : ""); return 1; }
	return 0;
}
static int h_set_menu(const nc_cmd *c, int n, char **a)
{
	int all = nc_flag(&n, a, "--all");
	if (n > 1) return nc_usage(c);
	nset_menu(&nc_cfg, stdout, n ? a[0] : NULL, all);
	return 0;
}
static int h_set_get(const nc_cmd *c, int n, char **a) { char e[400] = ""; if (n != 1) return nc_usage(c); return nc_set_rc(nset_get(&nc_cfg, a[0], stdout, e, sizeof e), e); }
static int h_set_set(const nc_cmd *c, int n, char **a) { char e[600] = "", path[512]; if (n != 2) return nc_usage(c); return nc_set_rc(nset_set(nc_cfg_path(path, sizeof path), a[0], a[1], stdout, e, sizeof e), e); }
static int h_set_toggle(const nc_cmd *c, int n, char **a) { char e[600] = "", path[512]; if (n != 1) return nc_usage(c); return nc_set_rc(nset_toggle(nc_cfg_path(path, sizeof path), a[0], stdout, e, sizeof e), e); }
static int h_set_reset(const nc_cmd *c, int n, char **a) { char e[600] = "", path[512]; if (n != 1) return nc_usage(c); return nc_set_rc(nset_reset(nc_cfg_path(path, sizeof path), a[0], stdout, e, sizeof e), e); }
static int h_set_check(const nc_cmd *c, int n, char **a) { int j = nc_flag(&n, a, "--json"); if (n) return nc_usage(c); return nset_check(stdout, j); }
static int h_set_schema(const nc_cmd *c, int n, char **a) { (void)c; (void)n; (void)a; nset_schema(stdout); return 0; }
static int h_set_api(const nc_cmd *c, int n, char **a) { char path[512]; (void)c; (void)n; (void)a; nset_dump_api(&nc_cfg, nc_cfg_path(path, sizeof path), stdout); return 0; }
static int h_set_pick(const nc_cmd *c, int n, char **a)
{
	char e[600] = "", path[512];
	int ch = nc_flag(&n, a, "--choices");
	const char *val = NULL;
	if (n == 2 && !strcmp(a[0], "--value")) { val = a[1]; n = 0; }
	if (n) return nc_usage(c);
	return nc_set_rc(nset_pick(&nc_cfg, nc_cfg_path(path, sizeof path), stdin, stdout, ch, val, e, sizeof e), e);
}
static int h_fw_preset(const nc_cmd *c, int n, char **a)
{
	char *v[2] = { "firewall.preset", NULL };
	if (n < 1) return nc_usage(c);
	v[1] = a[0];
	return h_cfg_set(c, 2, v);
}

static int h_help(const nc_cmd *c, int n, char **a);   /* help.c */
static int h_daemon(const nc_cmd *c, int n, char **a);   /* daemon.c */

/* ---- the table ----------------------------------------------------------------------------------------------------- */

#define R_NO NM_ROOT_NO
#define R_YES NM_ROOT_YES
#define R_WPA NM_ROOT_WPA
#define R_NEV NM_ROOT_NEVER
static const nc_cmd nc_table[] = {
	{ "status", "", h_status, R_NEV, NULL, "interfaces, Wi-Fi, Bluetooth and VPN at a glance (the default)", "" },
	{ "wifi list", "", h_wifi_list, R_WPA, "wifi", "scan and list visible networks (hidden ones as <hidden> + BSSID)", "Security is shown as OPEN, WEP, WPA, WPA2, WPA3 or 802.1X; the signal as dBm and percent." },
	{ "wifi scan", "", h_wifi_scan, R_WPA, "wifi", "the same list as TSV for scripts", "Columns: FLAG KNOWN SEC DBM PCT BSSID CHAN BAND NBSS HIDDEN NAME. Names are escaped (\\xNN for control bytes)." },
	{ "wifi info", "[SSID]", h_wifi_info, R_WPA, "wifi", "details of a network (default: the connected one)", "SSID, BSSIDs, security, channel and band, signal, rates, known/autoconnect, last connected." },
	{ "wifi connect", "SSID [PASSPHRASE] | --eap SSID IDENTITY PASSWORD", h_wifi_connect, R_WPA, "wifi", "join a network; 802.1X with --eap", "Without a passphrase a known or open network is joined. A wrong passphrase is reported as such." },
	{ "wifi disconnect", "", h_wifi_disconnect, R_WPA, "wifi", "leave the current network", "" },
	{ "wifi forget", "SSID", h_wifi_forget, R_WPA, "wifi", "remove a saved network (iwd only)", "" },
	{ "wifi wps", "pbc|pin [PIN]|cancel", h_wifi_wps, R_WPA, "wifi", "WPS push-button or PIN", "" },
	{ "wifi hotspot", "start SSID [PASSPHRASE] | stop", h_wifi_hotspot, R_WPA, "wifi", "share a connection as an access point", "" },
	{ "wifi known", "[autoconnect SSID on|off]", h_wifi_known, R_WPA, "wifi", "saved networks, and their autoconnect switch", "" },
	{ "bt list", "", h_bt_list, R_NO, "bluetooth", "known and discovered devices", "" },
	{ "bt connected", "", h_bt_connected, R_NO, "bluetooth", "connected devices with battery, one tab-separated line each", "" },
	{ "bt scan", "[SECONDS]", h_bt_scan, R_NO, "bluetooth", "discover devices, then list (SECONDS defaults to bluetooth.scan_s)", "" },
	{ "bt info", "NAME_OR_MAC", h_bt_info, R_NO, "bluetooth", "details of a device: class, RSSI, battery, profiles", "" },
	{ "bt connect", "NAME_OR_MAC", h_bt_action, R_NO, "bluetooth", "connect a paired device", "" },
	{ "bt disconnect", "NAME_OR_MAC", h_bt_action, R_NO, "bluetooth", "disconnect a device", "" },
	{ "bt pair", "NAME_OR_MAC [--pin PIN]", h_bt_action, R_NO, "bluetooth", "pair a device (--pin answers every prompt)", "" },
	{ "bt trust", "NAME_OR_MAC", h_bt_action, R_NO, "bluetooth", "trust a device", "" },
	{ "bt remove", "NAME_OR_MAC", h_bt_action, R_NO, "bluetooth", "forget a device", "" },
	{ "bt power", "on|off", h_bt_power, R_NO, "bluetooth", "switch the adapter", "" },
	{ "bt agent", "[SECONDS]", h_bt_agent, R_NO, "bluetooth", "run the pairing agent (PIN/passkey prompts on this terminal)", "" },
	{ "net list", "", h_net_list, R_NO, "net", "interfaces with addresses, gateways, routes", "" },
	{ "net show", "IFACE", h_net_show, R_NO, "net", "one interface with link speed and live rx/tx rate", "" },
	{ "net up", "IFACE", h_net_up, R_YES, "net", "set the link up", "" },
	{ "net down", "IFACE", h_net_down, R_YES, "net", "set the link down", "" },
	{ "net set", "IFACE ADDR/LEN [GATEWAY]", h_net_set, R_YES, "net", "static address (and default gateway)", "" },
	{ "net dhcp", "IFACE", h_net_dhcp, R_YES, "net", "get a lease with the built-in DHCP client and apply it", "Needs net.dhcp = yes." },
	{ "net dns", "IFACE NS... | IFACE clear", h_net_dns, R_YES, "net", "set or clear DNS servers", "Where they go is config net.dns_mode." },
	{ "net profile list", "", h_prof_list, R_NO, "net", "saved profiles (/etc/netman/NAME.conf)", "" },
	{ "net profile save", "NAME IFACE dhcp|ADDR/LEN [GATEWAY [DNS...]]", h_prof_save, R_YES, "net", "create or replace a profile", "" },
	{ "net profile apply", "NAME", h_prof_apply, R_YES, "net", "bring a profile up", "" },
	{ "roam status", "", h_roam_status, R_NO, "roaming", "probe setting and the score of each live interface", "" },
	{ "roam prefer", "PROFILE PRIORITY", h_roam_prefer, R_YES, "roaming", "set a profile priority (higher wins)", "" },
	{ "tor up", "", h_tor, R_YES, "tor", "start Tor and the fail-closed firewall (transparent mode: all TCP + DNS via Tor, everything else dropped)", "Needs tor installed. Rules go in BEFORE tor starts and stay until `tor down`. Threat model: see the readme; Tor does not anonymise logged-in accounts." },
	{ "tor down", "", h_tor, R_YES, "tor", "stop Tor, then remove the firewall table", "" },
	{ "tor status", "", h_tor, R_NO, "tor", "mode, bootstrap %, circuits, exit ip, bridges, hidden services, SOCKS settings", "" },
	{ "tor newnym", "", h_tor, R_YES, "tor", "new Tor identity: fresh circuits for new connections", "" },
	{ "tor bridge", "add LINE | clear", h_tor, R_YES, "tor", "set or clear obfs4 / snowflake bridges", "LINE e.g. 'obfs4 1.2.3.4:443 FINGERPRINT cert=... iat-mode=0'." },
	{ "tor exit", "CC|off", h_tor, R_YES, "tor", "force the exit country (strict)", "" },
	{ "tor hs", "add NAME PORT HOST:PORT | list | del NAME", h_tor, R_YES, "tor", "onion services: publish a local port as a .onion", "" },
	{ "vpn list", "", h_vpn, R_NO, "vpn", "VPN profiles (WireGuard, OpenVPN, IPsec/IKEv2, L2TP, OpenConnect) and their state", "" },
	{ "ssh status", "", h_ssh, R_NO, "ssh", "SSH profiles and connections: state, user@host:port, reconnects", "Rows: NAME up|connecting|down user@host:port. The same list is part of the Access tab." },
	{ "ssh save", "NAME host=H [user=U key=PATH jump=J1,J2 port=N forward=L:... keepalive=N control=yes reconnect=yes tun=L:R strict=yes|accept-new]", h_ssh, R_YES, "ssh", "create or change an SSH profile", "Forwards: forward=L:8080:db:5432 (local), R:9000:localhost:22 (remote), D:1080 (SOCKS); repeat forward= up to 8 times. strict accepts only yes or accept-new: netman never turns host key checking off, and a profile that asks for it is refused. Stored as NAME.ssh." },
	{ "ssh show", "NAME", h_ssh, R_NO, "ssh", "print a profile", "" },
	{ "ssh argv", "NAME", h_ssh, R_NO, "ssh", "print the exact ssh command line a profile runs (nothing is started)", "" },
	{ "ssh up", "NAME", h_ssh, R_YES, "ssh", "start the connection in the background; it reconnects with backoff when it drops", "A supervisor keeps ssh -N running, logs to the state dir, and assigns tun_addr once an ssh -w device exists." },
	{ "ssh down", "NAME", h_ssh, R_YES, "ssh", "stop the connection and its supervisor", "" },
	{ "ssh apply", "", h_ssh, R_YES, "ssh", "start every profile with auto = yes", "" },
	{ "ssh hostkey", "NAME", h_ssh, R_NO, "ssh", "fetch and show the host key fingerprint (ssh-keyscan + ssh-keygen -lf)", "Compare it with what the server's admin gave you, then `ssh trust`." },
	{ "ssh trust", "NAME SHA256:FP [HOST]", h_ssh, R_YES, "ssh", "store the host key only if its fingerprint equals FP", "Safer than accept-new: the key goes into the known_hosts file only when the fingerprint you typed matches what the host presents." },
	{ "ssh check", "NAME", h_ssh, R_NO, "ssh", "is the ControlMaster alive (ssh -O check)", "" },
	{ "ssh exec", "NAME COMMAND...", h_ssh, R_NO, "ssh", "run a command over the profile's ControlMaster", "" },
	{ "ssh del", "NAME", h_ssh, R_YES, "ssh", "delete a profile (stop it first)", "" },
	{ "mesh status", "", h_mesh, R_NO, "mesh", "mesh profiles: state, kind, device, peers handshaked/total", "The same list is part of the Access tab." },
	{ "mesh save", "NAME kind=batman ifaces=A,B | kind=wg self=NODE [k=v...]", h_mesh, R_YES, "mesh", "create or change a mesh profile", "batman: ifaces orig_interval gw_mode hop_penalty mtu addr. wg: self port prefix keepalive key addr. Stored as NAME.mesh." },
	{ "mesh show", "NAME", h_mesh, R_NO, "mesh", "print a profile", "" },
	{ "mesh init", "NAME", h_mesh, R_YES, "mesh", "generate this node's WireGuard private key (mode 0600) and print the public key; never overwrites", "" },
	{ "mesh node", "NAME add NODE PUBKEY ENDPOINT|- ADDRESS | del NODE | list", h_mesh, R_YES, "mesh", "edit the WireGuard mesh peer list", "One list for every node. ENDPOINT - means the node is not reachable directly (it must connect to you)." },
	{ "mesh gen", "NAME [NODE]", h_mesh, R_NO, "mesh", "print the wg-quick config of a node (default: this one)", "Every other node becomes a peer with AllowedIPs = its mesh address only. The private key is filled in only for this node." },
	{ "mesh up", "NAME", h_mesh, R_YES, "mesh", "bring the mesh up (batman: ip link add type batadv; wg: netlink, no wg binary)", "" },
	{ "mesh down", "NAME", h_mesh, R_YES, "mesh", "remove the mesh device", "" },
	{ "mesh apply", "", h_mesh, R_YES, "mesh", "bring up every mesh profile with auto = yes", "" },
	{ "mesh neighbors", "NAME", h_mesh, R_NO, "mesh", "batman-adv neighbours (needs batctl)", "" },
	{ "mesh del", "NAME", h_mesh, R_YES, "mesh", "delete a profile (the peer list and key file are kept)", "" },
	{ "bond status", "", h_bond, R_NO, "bonding", "bonds: state, mode, slaves up/total, active slave", "The same list is the Bond tab." },
	{ "bond modes", "", h_bond, R_NO, "bonding", "the bonding modes and what each needs from the switch", "" },
	{ "bond show", "NAME", h_bond, R_NO, "bonding", "live state and profile of a bond", "" },
	{ "bond add", "NAME [KEY=VALUE...] SLAVE...", h_bond, R_YES, "bonding", "create a bond and enslave interfaces", "e.g. `bond add bond0 mode=802.3ad miimon=100 eth0 eth1`. Shares the code and NAME.ent profiles of `ent save NAME bond`." },
	{ "bond del", "NAME", h_bond, R_YES, "bonding", "delete the bond", "" },
	{ "bond slave", "add|del NAME IFACE", h_bond, R_YES, "bonding", "add or remove one slave of a bond", "" },
	{ "bond apply", "", h_bond, R_YES, "bonding", "re-create every saved bond", "" },
	{ "tunnel status", "", h_tunnel, R_NO, "tunnel", "tunnels: state, kind, local>remote, mtu, rx/tx", "The same list is the Tunnel tab." },
	{ "tunnel save", "NAME kind=gre|gretap|ipip|sit|vxlan|geneve|l2tp local=A remote=B [k=v...]", h_tunnel, R_YES, "tunnel", "create or change a tunnel profile", "Keys: link addr key ttl mtu auto vni port group, l2tp: tunnel_id peer_tunnel_id session_id peer_session_id encap lport rport. mtu = auto subtracts the encapsulation overhead from the underlay MTU. Stored as NAME.tun." },
	{ "tunnel show", "NAME", h_tunnel, R_NO, "tunnel", "print a profile", "" },
	{ "tunnel mtu", "NAME", h_tunnel, R_NO, "tunnel", "show the underlay MTU, the overhead and the tunnel MTU `auto` picks", "" },
	{ "tunnel up", "NAME", h_tunnel, R_YES, "tunnel", "create the tunnel device, set mtu and address, bring it up", "" },
	{ "tunnel down", "NAME", h_tunnel, R_YES, "tunnel", "delete the tunnel device", "" },
	{ "tunnel apply", "", h_tunnel, R_YES, "tunnel", "bring up every tunnel with auto = yes", "" },
	{ "tunnel del", "NAME", h_tunnel, R_YES, "tunnel", "delete a profile", "" },
	{ "vpn import", "FILE [NAME]", h_vpn, R_YES, "vpn", "import a VPN profile: WireGuard / OpenVPN / NetworkManager .nmconnection / strongSwan conf / netman .vpn (into /etc/netman/vpn, mode 0600)", "Refuses to overwrite. Converts NetworkManager keyfiles (wireguard, openvpn, strongswan, l2tp, openconnect) and strongSwan swanctl.conf / ipsec.conf; PPTP is refused (insecure). Passwords kept in secret stores are not imported; the note says what was left out. Directory override: env NETMAN_VPN_CONF_DIR." },
	{ "vpn info", "NAME", h_vpn, R_YES, "vpn", "everything known about one profile: endpoint, handshake, transfer, allowed ips, split or full tunnel, kill switch", "" },
	{ "vpn up", "NAME [WAIT_S]", h_vpn, R_YES, "vpn", "bring a tunnel up (plus the kill switch if vpn.killswitch)", "" },
	{ "vpn down", "NAME", h_vpn, R_YES, "vpn", "take a tunnel down", "" },
	{ "vpn status", "[NAME]", h_vpn, R_NO, "vpn", "tunnel state, handshake, transfer", "" },
	{ "vpn run", "NAME COMMAND...", h_vpn, R_YES, "vpn", "run one command through the tunnel in its own namespace", "" },
	{ "vpn killswitch", "NAME on|off", h_vpn, R_YES, "vpn", "nftables kill switch for a tunnel", "" },
	{ "vpn providers", "", h_vpn, R_NO, "vpn", "supported providers (Mullvad, NordVPN)", "" },
	{ "vpn relays", "PROVIDER [COUNTRY]", h_vpn, R_NO, "vpn", "list a provider's relays (fetches with curl)", "" },
	{ "vpn connect", "PROVIDER PROFILE [COUNTRY [CITY]] [--fastest] [--via COUNTRY]", h_vpn, R_YES, "vpn", "write a profile for a provider relay", "" },
	{ "fw show", "", h_fw_show, R_YES, NULL, "the ruleset netman owns, as loaded", "" },
	{ "fw plan", "[PRESET]", h_fw_plan, R_NO, NULL, "print the ruleset that would be applied", "" },
	{ "fw apply", "[PRESET]", h_fw_apply, R_YES, "firewall", "apply atomically; rolls back unless confirmed", "Needs firewall.enabled = yes. firewall.confirm_s sets the window." },
	{ "fw diff", "[PRESET]", h_fw_diff, R_YES, NULL, "compare the plan with what was last applied", "" },
	{ "fw confirm", "", h_fw_confirm, R_YES, "firewall", "keep the applied rules", "" },
	{ "fw rollback", "", h_fw_rollback, R_YES, "firewall", "restore the previous rules now", "" },
	{ "fw preset", "workstation|lockdown", h_fw_preset, R_NEV, NULL, "set the default preset (config firewall.preset)", "" },
	{ "metrics show", "", h_metrics_show, R_NO, "metrics", "per-interface rates and totals", "" },
	{ "metrics record", "", h_metrics_record, R_YES, "metrics", "append one sample per interface to metrics.dir", "" },
	{ "metrics watch", "[COUNT]", h_metrics_watch, R_NO, "metrics", "print rates every metrics.interval_s seconds", "" },
	{ "bridge list", "", h_ent_list, R_NO, "bridge", "saved bridge profiles", "" },
	{ "bridge show", "NAME", h_ent_show, R_YES, "bridge", "live state of a bridge profile's device", "" },
	{ "bridge save", "NAME [KEY=VALUE...]", h_ent_save, R_YES, "bridge", "create or replace a bridge profile", "Keys are the profile keys, e.g. `bridge save br0 member=eth0 member=eth1 stp=yes vlan_filtering=yes`. Stored as NAME.ent in the netman config directory." },
	{ "bridge add", "NAME", h_ent_add, R_YES, "bridge", "create the bridge and enslave its members", "" },
	{ "bridge del", "NAME", h_ent_del, R_YES, "bridge", "tear the bridge down", "" },
	{ "vlan list", "", h_ent_list, R_NO, "vlan", "saved vlan / macvlan / ipvlan / veth / dummy profiles", "" },
	{ "vlan show", "NAME", h_ent_show, R_YES, "vlan", "live state of a profile's device", "" },
	{ "vlan save", "NAME [KIND] [KEY=VALUE...]", h_ent_save, R_YES, "vlan", "create or replace a profile", "KIND: vlan (default; QinQ with proto=802.1ad) macvlan ipvlan veth dummy, e.g. `vlan save lan10 parent=eth0 id=10`." },
	{ "vlan add", "NAME", h_ent_add, R_YES, "vlan", "create the device", "" },
	{ "vlan del", "NAME", h_ent_del, R_YES, "vlan", "delete the device", "" },
	{ "route list", "", h_ent_list, R_NO, "route", "saved route / rule / ecmp profiles", "" },
	{ "route show", "NAME", h_ent_show, R_YES, "route", "live state of a profile's routes", "" },
	{ "route save", "NAME [KIND] [KEY=VALUE...]", h_ent_save, R_YES, "route", "create or replace a profile", "KIND: route (default) rule ecmp." },
	{ "route add", "NAME", h_ent_add, R_YES, "route", "install the routes / rules of a profile", "" },
	{ "route del", "NAME", h_ent_del, R_YES, "route", "remove them again", "" },
	{ "route ecmp", "NAME", h_ent_ecmp, R_YES, "route", "run the multi-uplink failover loop for an ecmp profile", "Probes each uplink with an ICMP echo bound to its interface; fail_after / ok_after consecutive results flip it, the default route (metric 50) follows. Ctrl-C stops." },
	{ "link list", "", h_ent_list, R_NO, "link", "saved link / ipv6 / wol profiles", "" },
	{ "link show", "NAME", h_ent_show, R_YES, "link", "live state of the profile's interface setting", "" },
	{ "link save", "NAME [KIND] [KEY=VALUE...]", h_ent_save, R_YES, "link", "create or replace a profile", "KIND: link (default: ethtool, MTU) ipv6 wol, e.g. `link save nic0 link iface=eth0 mtu=9000`." },
	{ "link add", "NAME", h_ent_add, R_YES, "link", "apply the setting", "" },
	{ "link del", "NAME", h_ent_del, R_YES, "link", "undo it where that is possible", "" },
	{ "dot1x list", "", h_ent_list, R_NO, "dot1x", "saved wired 802.1X profiles", "" },
	{ "dot1x show", "NAME", h_ent_show, R_YES, "dot1x", "whether the supplicant of the profile runs", "" },
	{ "dot1x save", "NAME [KEY=VALUE...]", h_ent_save, R_YES, "dot1x", "create or replace a profile (stored 0600)", "" },
	{ "dot1x add", "NAME", h_ent_add, R_YES, "dot1x", "start the wpa_supplicant of the interface", "" },
	{ "dot1x del", "NAME", h_ent_del, R_YES, "dot1x", "stop it", "" },
	{ "tether list", "", h_ent_list, R_NO, "tether", "saved tethering profiles", "" },
	{ "tether save", "NAME [KEY=VALUE...]", h_ent_save, R_YES, "tether", "create or replace a tethering profile", "Share the uplink out of a USB / Bluetooth device or take one in; sharing changes firewall and forwarding." },
	{ "tether add", "NAME", h_ent_add, R_YES, "tether", "start tethering (nft table `inet netman_tether`, dnsmasq)", "" },
	{ "tether del", "NAME", h_ent_del, R_YES, "tether", "stop it", "" },
	{ "tether detect", "", h_ent_tether, R_NO, "tether", "detected USB (RNDIS/NCM/ECM/ipheth) and Bluetooth PAN tethering devices", "Tether profiles are saved and applied with `netman ent ...` (kind tether)." },
	{ "ent list", "", h_ent_list, R_NO, NULL, "every saved link profile (old all-in-one group: bridge, vlan, route, link, dot1x, tether ...)", "" },
	{ "ent show", "NAME", h_ent_show, R_YES, NULL, "live state of a profile's device", "" },
	{ "ent save", "NAME KIND [KEY=VALUE...]", h_ent_save, R_YES, NULL, "create or replace a profile", "KIND: bond team bridge vlan macvlan ipvlan veth dummy tether dot1x route rule ecmp link ipv6 wol. Keys are the profile keys, e.g. `ent save bond0 bond mode=802.3ad member=eth0 member=eth1 miimon=100`. Stored as NAME.ent in the netman config directory." },
	{ "ent add", "NAME", h_ent_add, R_YES, NULL, "create the device / install the routes of a profile", "The module of the profile's kind must be enabled. Everything goes through rtnetlink, ethtool ioctls and /proc/sys; only nft, dnsmasq and wpa_supplicant are ever exec'd, and only for tether and 802.1X." },
	{ "ent del", "NAME", h_ent_del, R_YES, NULL, "tear a profile's device / routes down", "" },
	{ "ent apply", "", h_ent_apply, R_YES, NULL, "apply every saved profile of an enabled module in dependency order", "dummy/veth, bond/team, bridge, vlan/macvlan/ipvlan, link/ipv6/wol, route/rule/ecmp, tether/dot1x." },
	{ "ent ecmp", "NAME", h_ent_ecmp, R_YES, NULL, "run the multi-uplink failover loop for an ecmp profile (= route ecmp)", "" },
	{ "ent tether", "", h_ent_tether, R_NO, "tether", "detected tethering devices (= tether detect)", "" },
	{ "wol", "IFACE MAC", h_wol, R_YES, "link", "send a Wake-on-LAN magic packet out of IFACE", "UDP broadcast to port 9. Setting the NIC itself to wake on LAN is `link save NAME wol iface=IFACE wol=g`." },
	{ "keys status", "", h_keys_status, R_NO, "keys", "expiry of SSH keys and certificates, GPG keys and licences (exit 1 when any needs attention)", "Read-only. SSH: NAME.pub with a private NAME in keys.dir (WEAK when group or other can read it) and the Valid: window of NAME-cert.pub (ssh-keygen -L). GPG: gpg --list-secret-keys, subkeys too. Licences: the .lic files of licence.dir. Warns inside keys.warn_days." },
	{ "licence status", "", h_lic_status, R_NO, "licence", "licences and their expiry (exit 1 when any expires soon or has)", "Files NAME.lic in licence.dir, optional keys owner, cost (price of one term) and currency (EUR). Warns inside licence.warn_days; the last line sums the renewals due in the next 365 days per currency." },
	{ "licence renew", "NAME", h_lic_renew, R_YES, "licence", "renew a licence through licence.renew_hook", "The hook gets NAME CURRENT_PATH NEW_PATH and writes the new licence; netman checks it names the same licence and expires later, then swaps atomically and keeps NAME.lic.prev. netman itself never contacts a network." },
	{ "key rotate", "NAME", h_key_rotate, R_YES, "licence", "new WireGuard key for NAME; prints the new public key", "Writes NAME.key mode 0600, keeps the old one as NAME.key.prev, then runs licence.key_apply_hook (NAME PUBKEY); if the hook fails the old key is restored. No `wg` binary needed." },
	{ "key show", "NAME", h_key_show, R_YES, "licence", "public key of NAME.key", "" },
	{ "wg show", "[IF]", h_wg_show, R_YES, "wireguard", "live WireGuard state: port, peers, endpoint, allowed ips, handshake age, transfer", "Without IF: every profile of the vpn directory that is up. Reading the device needs root." },
	{ "wg genkey", "", h_wg_genkey, R_NO, "wireguard", "new private key on stdout (nothing is written)", "" },
	{ "wg pubkey", "", h_wg_pubkey, R_NO, "wireguard", "public key for the private key on stdin", "" },
	{ "wg genpsk", "", h_wg_genpsk, R_NO, "wireguard", "new preshared key on stdout", "" },
	{ "wg peer add", "IF PUBKEY [allowed=IP,..] [endpoint=HOST:PORT] [keepalive=S] [psk-file=FILE]", h_wg_peer_add, R_YES, "wireguard", "add or update ONE peer on a running interface; the other peers and their sessions are not touched", "Allowed ips are written as given (host bits masked). Routes are not changed: a peer inside the interface's own subnet needs none, anything else is a route you add (or put in the profile). A key that already exists has its allowed ips, endpoint and keepalive replaced." },
	{ "wg peer del", "IF PUBKEY", h_wg_peer_del, R_YES, "wireguard", "remove one peer from a running interface", "Exit 1 when the interface has no such peer." },
	{ "wg peer endpoint", "IF PUBKEY HOST:PORT", h_wg_peer_endpoint, R_YES, "wireguard", "point an existing peer at a new endpoint (roaming server, new IP) without restarting", "Never creates a peer: an unknown key is an error." },
	{ "config show", "", h_cfg_show, R_NEV, NULL, "every setting with its value and where it came from", "" },
	{ "config check", "", h_cfg_check, R_NEV, NULL, "validate the config files and environment", "Errors are FILE:LINE with a did-you-mean for unknown keys." },
	{ "config set", "SECTION.KEY VALUE", h_cfg_set, R_NEV, NULL, "edit the user config file (atomic, comments kept)", "" },
	{ "settings", "", h_set_list, R_NEV, NULL, "the settings panel's data as a list: key, value, where it comes from, what it does (= settings list)", "The TUI shows it as the Settings tab of `netman -tui`. Everything below works on the same schema (src/settings.c)." },
	{ "settings list", "[SECTION|TAB] [--all]", h_set_list, R_NEV, NULL, "every setting: key, value, source (default/system/user/env), description", "Settings of a module that is switched off are left out; --all lists them. [restart] = needs a restart of the thing that reads it, [root] = acting on it needs root." },
	{ "settings get", "KEY", h_set_get, R_NEV, NULL, "print the effective value of one setting", "" },
	{ "settings set", "KEY VALUE", h_set_set, R_NEV, NULL, "validate and write one setting into the user file (atomic, comments kept)", "Same as config set, plus a note when the change needs a restart or an environment variable overrides it." },
	{ "settings toggle", "KEY", h_set_toggle, R_NEV, NULL, "flip a yes/no setting", "" },
	{ "settings reset", "KEY", h_set_reset, R_NEV, NULL, "remove the setting from the user file (back to the system file or the default)", "" },
	{ "settings check", "[--json]", h_set_check, R_NEV, NULL, "validate the config files and environment; --json for scripts", "Exit 1 with FILE:LINE when something is wrong. Lists the settings an environment variable overrides." },
	{ "settings schema", "", h_set_schema, R_NEV, NULL, "the schema in the pipe format of desktop's settings.schema (key|type|extra|apply|default|label)", "" },
	{ "settings --dump-api", "", h_set_api, R_NEV, NULL, "JSON: the whole schema, the current values and where each one comes from", "For a launcher or panel that hosts netman's settings: tabs, then one object per setting with type, range or choices, default, value, source, needs_root, restart, gate and hidden." },
	{ "settings menu", "[SECTION|TAB] [--all]", h_set_menu, R_NEV, NULL, "dmenu-ready lines: `section.key = value  # description`", "netman settings menu | dmenu -l 20 | netman settings pick" },
	{ "settings pick", "[--choices] [--value VALUE]", h_set_pick, R_NEV, NULL, "read the chosen menu line on stdin, offer the values in a menu and set the one chosen", "The value menu is $NETMAN_MENU (a shell command, default `dmenu -p \"$NETMAN_MENU_PROMPT\"`); nothing chosen = nothing changed. --choices prints the choices instead; --value V sets V without asking." },
	{ "daemon", "[--bus ADDRESS]", h_daemon, R_YES, "nmapi", "serve the NetworkManager D-Bus API (drop-in for NM clients)", "Claims org.freedesktop.NetworkManager on the system bus (fails if a NetworkManager owns it) and answers until SIGTERM. --bus selects another bus, e.g. a private dbus-daemon. The subset that is implemented is described at the top of src/mods/nmapi.c." },
	{ "config toggle", "SECTION.KEY", h_cfg_toggle, R_NEV, NULL, "flip a yes/no setting", "" },
	{ "config example", "", h_cfg_example, R_NEV, NULL, "print the documented example config", "" },
	{ "version", "", h_version, R_NEV, NULL, "print the version (also --version, -V)", "" },
	{ "help", "[TOPIC]", h_help, R_NEV, NULL, "this list, or the help for one command or group", "" },
	{ "-tui", "", NULL, R_WPA, NULL, "the terminal UI (also --tui, -t); ? inside shows help", "" },
};
#define NC_NTABLE ((int)(sizeof nc_table / sizeof *nc_table))

/* number of words of c->name that match argv[0..] (all of them) or 0 */
static int nc_words(const nc_cmd *c, int argc, char **argv)
{
	const char *p = c->name; int w = 0;
	while (*p) {
		size_t l = strcspn(p, " ");
		if (w >= argc || strlen(argv[w]) != l || strncmp(argv[w], p, l)) return 0;
		w++; p += l; if (*p == ' ') p++;
	}
	return w;
}
static const nc_cmd *nc_match(int argc, char **argv, int *words)
{
	const nc_cmd *best = NULL; int bw = 0;
	for (int i = 0; i < NC_NTABLE; i++) { int w = nc_words(&nc_table[i], argc, argv); if (w > bw) { bw = w; best = &nc_table[i]; } }
	*words = bw;
	return best;
}

#endif
