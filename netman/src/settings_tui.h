/* settings_tui.h - the Settings tab of the TUI (the last tab, under the normal tab bar). Included by tui.h after the row helpers; one translation unit.
 *
 * One tab, one scrollable list. The schema (settings.c) gives the categories: a first "Modules" category that holds every
 * section's `enabled` switch, then Wi-Fi, Bluetooth, Network ... A module's own category exists only while the module is enabled. A
 * category is a header line followed by its settings: checkbox for yes/no, value, source (default / system / user / env); the one-line
 * description and the details (default, range, flags) of the selected one sit below the list. The search bar is the line under the tab bar.
 * Keys: j k arrows move over the settings (headers are skipped), h l jump to the previous / next category (tab / shift-tab / 1-5 change
 * the main tab), enter/space toggles or cycles or edits, - + step, e edit, d reset to default, / search, esc clears the search. The files
 * are re-read each time the tab is selected. The mouse works (SGR 1006): click a row, click the selected row again to act, click the search
 * bar to search, the
 * wheel scrolls. Every change is written at once to the user config file (atomic, comments kept) and applied live where it is safe;
 * the schema's `restart` settings say "restart needed" instead.
 */
#ifndef NM_SETTINGS_TUI_H
#define NM_SETTINGS_TUI_H

enum { NM_K_MOUSE = 0x140 };
typedef struct { int b, x, y, rel; } nm_mouse_ev;
static nm_mouse_ev nm__mouse;                        /* the last mouse event read by nm__read_key */

#define NM_SS_MAXTAB 24
#define NM_SS_MAXROW 192                         /* settings + category headers */
typedef struct {
	netman_config c;                                /* working copy: what the files + environment say right now */
	char path[512];                                 /* the file edits go to */
	int tab, nvt, vt[NM_SS_MAXTAB];                 /* visible categories (0 = Modules, 1+i = schema tab i); tab is only the cursor memory of nm__ss_tabs */
	int sel[1], top[1];
	int rows[NM_SS_MAXROW], nrows;                  /* >= 0: a setting (config key); < 0: the header of category -1 - rows[i] */
	char dot[NM_SS_MAXROW];                         /* show the section.key name (the category mixes sections, or a search is on) */
	char filter[64];
	int typing;                                     /* '/' prompt open */
	int editing, len; char buf[300];
	char msg[300]; int msgerr;
	int lrow0, lrows;                               /* first screen row of the list and its height */
	int mouse_on;
} nm_sset;
static nm_sset nm__ss;
static void nm__apply_cfg(nm_ui *u);                /* defined next to the theme: pushes nm__ss.c into the running UI */

static const char *nm__ss_tabname(int id) { return id == 0 ? "Modules" : nset_tabname(id - 1); }

static int nm__ss_match(const char *hay, const char *needle) { return !*needle || nm__ci_has(hay, needle); }

/* does key k belong on tab id (0 = the Modules tab)? hidden = its module is off */
static int nm__ss_on_tab(const nm_sset *s, int k, int id)
{
	if (nset_hidden(&s->c, k)) return 0;
	if (id == 0) return nset_is_gate(k);
	return !nset_is_gate(k) && nset_tab_index(k) == id - 1;
}

static void nm__ss_tabs(nm_sset *s)
{
	int keep = s->nvt ? s->vt[s->tab] : 0, n = nset_ntabs();
	s->nvt = 0;
	for (int id = 0; id <= n && s->nvt < NM_SS_MAXTAB; id++)
		for (int k = 0; k < NC_N; k++) if (nm__ss_on_tab(s, k, id)) { s->vt[s->nvt++] = id; break; }
	s->tab = 0;
	for (int i = 0; i < s->nvt; i++) if (s->vt[i] == keep) s->tab = i;
}

static int nm__ss_slot(const nm_sset *s) { (void)s; return 0; }

static int nm__ss_in_view(const nm_sset *s, int k, int id)   /* is key k listed under category id right now (search or not)? */
{
	if (s->filter[0]) {
		char full[96], hay[400];
		if (nset_hidden(&s->c, k) || (nset_is_gate(k) ? 0 : nset_tab_index(k) + 1) != id) return 0;
		netman_config_fullname(k, full, sizeof full);
		snprintf(hay, sizeof hay, "%s %s", full, netman_config_doc(k));
		return nm__ss_match(hay, s->filter);
	}
	return nm__ss_on_tab(s, k, id);
}

static void nm__ss_select_key(nm_sset *s, int k)   /* put the cursor on key k when it is listed */
{
	for (int i = 0; i < s->nrows; i++) if (s->rows[i] == k) { s->sel[0] = i; return; }
}

static void nm__ss_rows(nm_sset *s)
{
	s->nrows = 0;
	for (int c = 0; c < s->nvt; c++) {
		int id = s->vt[c], head = -1, nsec = 0;
		char first[32] = "";
		for (int k = 0; k < NC_N && s->nrows < NM_SS_MAXROW - 1; k++) {
			if (!nm__ss_in_view(s, k, id)) continue;
			if (head < 0) { head = s->nrows; s->dot[s->nrows] = 0; s->rows[s->nrows++] = -1 - id; }
			if (!first[0]) snprintf(first, sizeof first, "%s", netman_config_section(k));
			else if (strcmp(first, netman_config_section(k))) nsec = 1;
			s->dot[s->nrows] = 0;
			s->rows[s->nrows++] = k;
		}
		if (head >= 0) for (int i = head + 1; i < s->nrows && s->rows[i] >= 0; i++) s->dot[i] = s->filter[0] || id == 0 || nsec;
	}
	if (s->sel[0] >= s->nrows) s->sel[0] = s->nrows - 1;
	if (s->sel[0] < 0) s->sel[0] = 0;
	if (s->nrows && s->rows[s->sel[0]] < 0 && s->sel[0] + 1 < s->nrows) s->sel[0]++;   /* never rest on a header */
}

static void nm__ss_msg(nm_sset *s, int err, const char *fmt, ...)
{
	va_list ap;
	va_start(ap, fmt);
	vsnprintf(s->msg, sizeof s->msg, fmt, ap);
	va_end(ap);
	s->msgerr = err;
}

static int nm__ss_cur(const nm_sset *s);

static void nm__ss_reload(nm_ui *u)
{
	nm_sset *s = &nm__ss;
	char err[400];
	int k = nm__ss_cur(s);
	if (netman_config_load(&s->c, err, sizeof err)) { nm__ss_msg(s, 1, "%s", err); return; }
	nm__apply_cfg(u);
	nm__ss_tabs(s);
	nm__ss_rows(s);
	if (k >= 0) nm__ss_select_key(s, k);
}

static void nm__ss_open(nm_ui *u)
{
	nm_sset *s = &nm__ss;
	memset(s, 0, sizeof *s);
	if (!netman_config_user_path(s->path, sizeof s->path)) snprintf(s->path, sizeof s->path, "(no HOME: cannot save)");
	{
		char err[400];
		if (netman_config_load(&s->c, err, sizeof err)) { netman_config_defaults(&s->c); nm__ss_msg(s, 1, "%s", err); }
	}
	nm__ss_tabs(s);
	nm__ss_rows(s);
	(void)u;
}

/* the Settings tab was selected: (re)load the files, so edits made elsewhere show, and turn the mouse reporting on */
static void nm__ss_enter(nm_ui *u)
{
	nm__ss_open(u);
	if (isatty(1) && write(1, "\x1b[?1000h\x1b[?1006h", 16)) { nm__ss.mouse_on = 1; }
}

static void nm__ss_leave(void)
{
	if (nm__ss.mouse_on && write(1, "\x1b[?1006l\x1b[?1000l", 16)) {}
	nm__ss.mouse_on = 0;
}

/* write KEY = VALUE; reload; say what happened */
static void nm__ss_apply(nm_ui *u, int k, const char *value)
{
	nm_sset *s = &nm__ss;
	char full[96], err[400], was[300];
	snprintf(was, sizeof was, "%s", netman_config_str(&s->c, k));
	netman_config_fullname(k, full, sizeof full);
	if (netman_config_set_file(s->path, full, value, err, sizeof err)) { nm__ss_msg(s, 1, "%s", err); return; }
	nm__ss_reload(u);
	if (!strcmp(nset_source(&s->c, k), "env")) nm__ss_msg(s, 0, "%s saved, but overridden by %s", full, s->c.origin[k] + 4);
	else if (nset_restart(k)) nm__ss_msg(s, 0, "%s saved: restart needed", full);
	else nm__ss_msg(s, 0, "%s = %s", full, netman_config_str(&s->c, k));
}

static void nm__ss_reset(nm_ui *u, int k)
{
	nm_sset *s = &nm__ss;
	char full[96], err[400];
	int rc;
	netman_config_fullname(k, full, sizeof full);
	rc = netman_config_unset_file(s->path, full, err, sizeof err);
	if (rc < 0) { nm__ss_msg(s, 1, "%s", err); return; }
	nm__ss_reload(u);
	if (rc) nm__ss_msg(s, 0, "%s is not set in %s", full, s->path);
	else if (!nset_is_default(&s->c, k)) nm__ss_msg(s, 0, "%s removed from the user file; still %s from %s", full, netman_config_str(&s->c, k), s->c.origin[k]);
	else nm__ss_msg(s, 0, "%s reset to the default (%s)", full, netman_config_default(k));
}

static int nm__ss_cur(const nm_sset *s) { int sl = nm__ss_slot(s); return s->nrows && s->sel[sl] < s->nrows && s->rows[s->sel[sl]] >= 0 ? s->rows[s->sel[sl]] : -1; }

/* enter / space / click on the selected row */
static void nm__ss_act(nm_ui *u, int dir)
{
	nm_sset *s = &nm__ss;
	int k = nm__ss_cur(s);
	if (k < 0) return;
	switch (nset_kind(k)) {
	case NSET_BOOL: nm__ss_apply(u, k, netman_config_bool(&s->c, k) ? "no" : "yes"); break;
	case NSET_ENUM: {
		char ch[40][24];
		int n = nset_choices(k, ch, 40), at = 0;
		for (int i = 0; i < n; i++) if (!strcmp(ch[i], netman_config_str(&s->c, k))) at = i;
		nm__ss_apply(u, k, ch[(at + dir + n) % n]);
		break;
	}
	default:
		s->editing = 1;
		snprintf(s->buf, sizeof s->buf, "%s", netman_config_str(&s->c, k));
		s->len = (int)strlen(s->buf);
		nm__ss_msg(s, 0, "editing: enter saves, esc cancels");
	}
}

static void nm__ss_step(nm_ui *u, int d)   /* + / - */
{
	nm_sset *s = &nm__ss;
	int k = nm__ss_cur(s);
	long lo, hi, v;
	char b[32];
	if (k < 0) return;
	if (nset_kind(k) == NSET_ENUM || nset_kind(k) == NSET_BOOL) { nm__ss_act(u, d); return; }
	if (!nset_range(k, &lo, &hi)) return;
	v = netman_config_int(&s->c, k) + d;
	if (v < lo || v > hi) { nm__ss_msg(s, 1, "%s must be from %ld to %ld", netman_config_name(k), lo, hi); return; }
	snprintf(b, sizeof b, "%ld", v);
	nm__ss_apply(u, k, b);
}

static void nm__ss_validate(nm_sset *s)   /* live message while typing */
{
	int k = nm__ss_cur(s);
	char norm[300], msg[300];
	if (k < 0) return;
	if (netman_config_check_value(k, s->buf, norm, sizeof norm, msg, sizeof msg)) nm__ss_msg(s, 1, "%s", msg);
	else nm__ss_msg(s, 0, "valid");
}

static void nm__ss_move(nm_sset *s, int d, int rows)   /* d settings down (up when negative); headers are stepped over */
{
	int step = d < 0 ? -1 : 1, left = d < 0 ? -d : d;
	if (s->nrows && s->rows[s->sel[0]] < 0 && s->sel[0] + 1 < s->nrows) s->sel[0]++;
	for (; left > 0; left--) {
		int i = s->sel[0] + step;
		while (i >= 0 && i < s->nrows && s->rows[i] < 0) i += step;
		if (i < 0 || i >= s->nrows) break;
		s->sel[0] = i;
	}
	if (s->sel[0] >= s->nrows) s->sel[0] = s->nrows - 1;
	if (s->sel[0] < 0) s->sel[0] = 0;
	{
		int at = s->sel[0], from = at > 0 && s->rows[at - 1] < 0 ? at - 1 : at;   /* the header above the first setting scrolls into view with it */
		if (from < s->top[0]) s->top[0] = from;
		if (at >= s->top[0] + rows) s->top[0] = at - rows + 1;
		if (s->top[0] < 0) s->top[0] = 0;
	}
	s->msg[0] = 0;
}

static int nm__ss_listrows(const nm_ui *u) { return u->h - 6 > 1 ? u->h - 6 : 1; }   /* rows 3 .. h-4 */

static void nm__ss_refilter(const nm_ui *u, nm_sset *s, int keep)   /* the filter changed: rebuild; the cursor stays on key `keep` when it is still listed, else goes to the top */
{
	s->sel[0] = 0; s->top[0] = 0;
	nm__ss_rows(s);
	if (keep >= 0) nm__ss_select_key(s, keep);
	nm__ss_move(s, 0, nm__ss_listrows(u));
}

static void nm__ss_cat(nm_ui *u, int dir)   /* h / l: the first setting of the previous / next category */
{
	nm_sset *s = &nm__ss;
	int at = s->sel[0], h = at, to;
	if (!s->nrows) return;
	while (h > 0 && s->rows[h] >= 0) h--;
	if (dir > 0) {
		to = at + 1;
		while (to < s->nrows && s->rows[to] >= 0) to++;
		if (to >= s->nrows) to = 0;
	} else if (at == h + 1) {
		to = h - 1;
		while (to > 0 && s->rows[to] >= 0) to--;
		if (to < 0) { to = s->nrows - 1; while (to > 0 && s->rows[to] >= 0) to--; }
	} else to = h;
	s->sel[0] = to + 1 < s->nrows ? to + 1 : to;
	s->top[0] = to;   /* the category starts at the top of the list */
	nm__ss_move(s, 0, nm__ss_listrows(u));
}

static void nm__ss_mouse(nm_ui *u)
{
	nm_sset *s = &nm__ss;
	const nm_mouse_ev *m = &nm__mouse;
	int rows = nm__ss_listrows(u), sl = nm__ss_slot(s);
	if (m->b == 64 || m->b == 65) { nm__ss_move(s, m->b == 64 ? -3 : 3, rows); return; }
	if ((m->b & 3) != 0 || (m->b & 32) || (m->b & 64) || m->rel) return;   /* plain left press only */
	if (s->editing || s->typing) return;
	if (m->y == 2) { int k = nm__ss_cur(s); s->typing = 1; s->filter[0] = 0; nm__ss_refilter(u, s, k); return; }   /* a click on the search bar starts a search */
	if (m->y >= s->lrow0 && m->y < s->lrow0 + s->lrows) {
		int idx = s->top[sl] + (m->y - s->lrow0);
		if (idx >= s->nrows || s->rows[idx] < 0) return;
		if (idx == s->sel[sl]) nm__ss_act(u, 1);
		else { s->sel[sl] = idx; s->msg[0] = 0; }
	}
}

static void nm_sset_key(nm_ui *u, int key)
{
	nm_sset *s = &nm__ss;
	int rows = nm__ss_listrows(u);
	if (key == NM_K_MOUSE) { nm__ss_mouse(u); return; }
	if (s->editing) {
		int k = nm__ss_cur(s);
		if (key == NM_K_ESC || key == 3) { s->editing = 0; nm__ss_msg(s, 0, "cancelled"); return; }
		if (key == NM_K_ENTER) {
			char norm[300], msg[300];
			if (k < 0 || netman_config_check_value(k, s->buf, norm, sizeof norm, msg, sizeof msg)) { nm__ss_msg(s, 1, "%s", k < 0 ? "nothing selected" : msg); return; }
			s->editing = 0;
			nm__ss_apply(u, k, s->buf);
			return;
		}
		if (key == NM_K_BS) { if (s->len > 0) { do s->len--; while (s->len > 0 && ((unsigned char)s->buf[s->len] & 0xC0) == 0x80); s->buf[s->len] = 0; } }
		else if (key >= 0x20 && key < 0x100 && s->len < (int)sizeof s->buf - 2) { s->buf[s->len++] = (char)key; s->buf[s->len] = 0; }
		nm__ss_validate(s);
		return;
	}
	if (s->typing) {
		if (key == NM_K_ESC) { int k = nm__ss_cur(s); s->typing = 0; s->filter[0] = 0; nm__ss_refilter(u, s, k); return; }
		if (key == NM_K_ENTER) { s->typing = 0; return; }
		if (key == NM_K_BS) { size_t l = strlen(s->filter); if (l) s->filter[l - 1] = 0; }
		else if (key >= 0x20 && key < 0x7f && strlen(s->filter) + 1 < sizeof s->filter) { size_t l = strlen(s->filter); s->filter[l] = (char)key; s->filter[l + 1] = 0; }
		nm__ss_refilter(u, s, -1);
		return;
	}
	switch (key) {
	case NM_K_ESC: if (s->filter[0]) { int k = nm__ss_cur(s); s->filter[0] = 0; nm__ss_refilter(u, s, k); } break;
	case 'j': case NM_K_DOWN: nm__ss_move(s, 1, rows); break;
	case 'k': case NM_K_UP: nm__ss_move(s, -1, rows); break;
	case NM_K_PGDN: nm__ss_move(s, rows, rows); break;
	case NM_K_PGUP: nm__ss_move(s, -rows, rows); break;
	case 'g': case NM_K_HOME: nm__ss_move(s, -1000, rows); break;
	case 'G': case NM_K_END: nm__ss_move(s, 1000, rows); break;
	case 'l': case NM_K_RIGHT: nm__ss_cat(u, 1); break;
	case 'h': case NM_K_LEFT: nm__ss_cat(u, -1); break;
	case NM_K_ENTER: case ' ': nm__ss_act(u, 1); break;
	case '+': case '=': nm__ss_step(u, 1); break;
	case '-': nm__ss_step(u, -1); break;
	case 'e': {
		int k = nm__ss_cur(s);
		if (k >= 0) { s->editing = 1; snprintf(s->buf, sizeof s->buf, "%s", netman_config_str(&s->c, k)); s->len = (int)strlen(s->buf); nm__ss_msg(s, 0, "editing: enter saves, esc cancels"); }
		break;
	}
	case 'd': { int k = nm__ss_cur(s); if (k >= 0) nm__ss_reset(u, k); break; }
	case '/': { int k = nm__ss_cur(s); s->typing = 1; s->filter[0] = 0; nm__ss_refilter(u, s, k); break; }
	default: break;
	}
}

static void nm_sset_render(const nm_ui *u, const nm_theme *t, FILE *o)
{
	nm_sset *s = &nm__ss;
	int w = u->w, h = u->h, rows = nm__ss_listrows(u), sl = nm__ss_slot(s), cur = nm__ss_cur(s), n = s->nrows;
	nm__Row r;
	/* clamp the scroll window for this size (the terminal may have been resized) */
	if (s->sel[sl] < s->top[sl]) s->top[sl] = s->sel[sl];
	if (s->sel[sl] >= s->top[sl] + rows) s->top[sl] = s->sel[sl] - rows + 1;
	if (s->top[sl] < 0) s->top[sl] = 0;
	/* row 1: title */
	nm__tabbar(u, t, o);
	/* row 2: the search bar */
	nm__row_init(&r, w);
	{
		int nkeys = 0;
		for (int i = 0; i < n; i++) if (s->rows[i] >= 0) nkeys++;
		nm__row_raw(&r, t->key);
		if (s->filter[0] || s->typing) {
			nm__row_fmt(&r, -1, " / %s%s", s->filter, s->typing ? "_" : "");
			nm__row_raw(&r, t->dim);
			nm__row_fmt(&r, -1, "   %d match%s (esc clears)", nkeys, nkeys == 1 ? "" : "es");
		} else {
			nm__row_add(&r, " / ", -1);
			nm__row_raw(&r, t->dim);
			nm__row_fmt(&r, -1, "search %d settings in %d sections   (h l: section)", nkeys, s->nvt);
		}
	}
	nm__row_raw(&r, t->reset);
	nm__row_emit(&r, t, o, 2);
	/* the list */
	s->lrow0 = 3; s->lrows = rows;
	{
		int nw = w >= 70 ? 26 : w >= 50 ? 22 : 16, tagw = w >= 60 ? 8 : 2, scroll = n > rows, lw = scroll ? w - 1 : w;
		for (int i = 0; i < rows; i++) {
			int idx = s->top[sl] + i, row = 3 + i, sel_row = idx == s->sel[sl] && idx < n;
			nm__row_init(&r, lw);
			if (idx < n && s->rows[idx] < 0) {   /* a category header: its name, then a rule to the edge */
				nm__row_raw(&r, t->key);
				nm__row_fmt(&r, -1, " %s ", nm__ss_tabname(-1 - s->rows[idx]));
				nm__row_raw(&r, t->dim);
				while (r.col < lw - 1) nm__row_add(&r, t->bx[4], 1);
				nm__row_raw(&r, t->reset);
			} else if (idx < n) {
				int k = s->rows[idx], isb = nset_kind(k) == NSET_BOOL, vw;
				char name[96], full[96], val[300], src[16];
				const char *vs = netman_config_str(&s->c, k), *sc = nset_source(&s->c, k);
				netman_config_fullname(k, full, sizeof full);
				nm__fit(name, sizeof name, s->dot[idx] ? full : netman_config_name(k), nw, t->ell);
				if (sel_row) nm__row_raw(&r, t->sel);
				if (isb) nm__row_fmt(&r, -1, " [%c] ", !strcmp(vs, "yes") ? 'x' : ' ');
				else nm__row_add(&r, "     ", -1);
				nm__row_fmt(&r, -1, "%-*s ", nw, name);
				vw = lw - r.col - 1 - tagw;
				if (vw < 4) vw = 4;
				if (sel_row && s->editing) {
					char eb[320];
					snprintf(eb, sizeof eb, "%s_", s->buf);
					if (nm__cells(eb) > vw) { const char *p = eb; while (nm__cells(p) > vw && *p) { unsigned cp; p += nm__dec(p, &cp); } nm__row_add(&r, p, vw); }
					else nm__row_add(&r, eb, vw);
				} else {
					if (!sel_row) nm__row_raw(&r, isb ? (!strcmp(vs, "yes") ? t->ok : t->dim) : "");
					snprintf(val, sizeof val, "%s", *vs ? vs : "(empty)");
					nm__fit(val, sizeof val, val, vw, t->ell);
					nm__row_add(&r, val, vw);
					if (!sel_row) nm__row_raw(&r, t->reset);
				}
				nm__row_pad(&r, lw - 1 - tagw);
				if (sel_row) nm__row_raw(&r, t->sel);
				else nm__row_raw(&r, !strcmp(sc, "env") ? t->warn : !strcmp(sc, "default") ? t->dim : t->key);
				if (tagw > 2) snprintf(src, sizeof src, " %-7s", !strcmp(sc, "default") ? "" : sc);
				else snprintf(src, sizeof src, " %c", !strcmp(sc, "default") ? ' ' : sc[0]);
				nm__row_add(&r, src, tagw);
				if (sel_row) nm__row_pad(&r, lw);
			} else if (i == 0 && n == 0) {
				nm__row_raw(&r, t->dim);
				nm__row_add(&r, s->filter[0] ? "  no setting matches (esc clears the search)" : "  nothing to show", -1);
			}
			nm__row_emit(&r, t, o, row);
			if (scroll) {
				int th = rows * rows / n, off, pos;
				if (th < 1) th = 1;
				off = s->top[sl];
				pos = n > rows ? off * (rows - th) / (n - rows) : 0;
				fprintf(o, "\x1b[%d;%dH%s%s%s", row, w, t->dim, i >= pos && i < pos + th ? t->thumb : t->track, t->reset);
			}
		}
	}
	/* description + details of the selected setting */
	nm__row_init(&r, w);
	if (cur >= 0) {
		nm__row_raw(&r, t->reset);
		nm__row_fmt(&r, -1, " %s", netman_config_doc(cur));
	}
	nm__row_emit(&r, t, o, h - 3);
	nm__row_init(&r, w);
	if (cur >= 0) {
		char rng[64] = "", ch[40][24], list[200] = "";
		long lo, hi;
		int nch = nset_choices(cur, ch, 40);
		if (nset_range(cur, &lo, &hi)) snprintf(rng, sizeof rng, "  %ld..%ld", lo, hi);
		if (nset_kind(cur) == NSET_ENUM) for (int i = 0; i < nch; i++) { size_t l = strlen(list); snprintf(list + l, sizeof list - l, "%s%s", i ? "|" : "  ", ch[i]); }
		nm__row_raw(&r, t->dim);
		nm__row_fmt(&r, -1, " default %s%s%s", *netman_config_default(cur) ? netman_config_default(cur) : "(empty)", rng, list);
		if (strcmp(nset_source(&s->c, cur), "default")) nm__row_fmt(&r, -1, "  now from %s (%s)", nset_source(&s->c, cur), s->c.origin[cur]);
		if (nset_restart(cur)) { nm__row_raw(&r, t->warn); nm__row_add(&r, "  restart needed", -1); }
		if (nset_needs_root(cur)) { nm__row_raw(&r, t->dim); nm__row_add(&r, "  acts as root", -1); }
	}
	nm__row_emit(&r, t, o, h - 2);
	/* message / validation line */
	nm__row_init(&r, w);
	if (s->msg[0]) { nm__row_raw(&r, s->msgerr ? t->err : t->ok); nm__row_fmt(&r, -1, " %s", s->msg); }
	nm__row_emit(&r, t, o, h - 1);
	/* key bar */
	nm__row_init(&r, w);
	nm__row_add(&r, " ", 1);
	if (s->editing) { nm__kb(&r, t, "enter", "save"); nm__kb(&r, t, "esc", "cancel"); }
	else if (s->typing) { nm__kb(&r, t, "enter", "keep"); nm__kb(&r, t, "esc", "clear"); }
	else {
		static const nm__Key kk[] = { { "enter", "set" }, { "d", "default" }, { "/", "search" }, { "e", "edit" }, { "+-", "step" }, { "h/l", "section" } };
		for (unsigned i = 0; i < sizeof kk / sizeof *kk; i++) {
			int need = nm__cells(kk[i].k) + 1 + nm__cells(kk[i].l) + 2;
			if (r.col + need + 9 > w) break;
			nm__kb(&r, t, kk[i].k, kk[i].l);
		}
		nm__kb(&r, t, "?", "help"); nm__kb(&r, t, "q", "quit");
	}
	nm__row_emit(&r, t, o, h);
}
#endif
