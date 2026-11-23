//! The window: a small classic Win32 app built from real system controls.

use crate::textview::{self as tv, Doc};
use crate::tray;
use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::sync::Arc;
use ttk_core::agents::{self, CLAUDE};
use ttk_core::audit;
use ttk_core::chat::{self, Block, B, QUEUED, SHORTENED, SUPERSEDED};
use ttk_core::export::{self, Format, Level};
use ttk_core::handoff;
use ttk_core::redact::{self, Redactor};
use ttk_core::replay::{self, Version};
use ttk_core::scan::{self, Disk, Index, Q};
use ttk_core::search::{self, Hit};
use ttk_core::settings::{self, INTERVALS};
use ttk_core::update;
use ttk_core::vault;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::Com::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, SetProcessWorkingSetSize};
use windows_sys::Win32::UI::Controls::Dialogs::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// Default and smallest window sizes, in 96-dpi units.
const W: i32 = 940;
const H: i32 = 620;
const MIN_W: i32 = 860;
const MIN_H: i32 = 560;
const CAPTION: i32 = 22;
const EDGE: i32 = 5;

const WM_SCAN_PROGRESS: u32 = WM_APP + 1;
const WM_SCAN_DONE: u32 = WM_APP + 2;
const WM_REPLAY_DONE: u32 = WM_APP + 3;
const WM_CHAT_DONE: u32 = WM_APP + 4;
const WM_RESTORE_DONE: u32 = WM_APP + 5;
const WM_SEL: u32 = WM_APP + 6;
const WM_PREVIEW_DONE: u32 = WM_APP + 7;
const WM_SEARCH_DONE: u32 = WM_APP + 8;
const WM_VAULT_DONE: u32 = WM_APP + 9;
const WM_FIND_CHAT_DONE: u32 = WM_APP + 10;
const WM_SHOW_ME: u32 = WM_APP + 11;
const WM_UPDATE_DONE: u32 = WM_APP + 12;
const TIMER_VAULT: usize = 1;
const TIMER_REWRAP: usize = 2;

const SS_ETCHEDHORZ: u32 = 0x10;
const SS_NOPREFIX: u32 = 0x80;
const SS_NOTIFY: u32 = 0x100;
const SS_RIGHT_: u32 = 0x2;
const SS_ENDELLIPSIS: u32 = 0x4000;
const SS_PATHELLIPSIS: u32 = 0x8000;
const ES_READONLY_: u32 = 0x800;
const BS_GROUPBOX_: u32 = 7;
const CBS_DROPDOWNLIST_: u32 = 3;
const LBS_NOTIFY_: u32 = 1;

const LVM_GETNEXTITEM: u32 = 0x100C;
const LVM_ENSUREVISIBLE: u32 = 0x1013;
const LVM_SETCOLUMNWIDTH_: u32 = 0x101E;
const LVM_SETITEMCOUNT_: u32 = 0x102F;
const LVM_SETITEMSTATE_: u32 = 0x102B;
const LVM_GETITEMSTATE_: u32 = 0x102C;
const LVM_SETEXT: u32 = 0x1036;
const LVM_INSERTCOLUMN: u32 = 0x1061;
const TCM_INSERTITEM: u32 = 0x133E;
const TCM_GETCURSEL_: u32 = 0x130B;
const TCM_SETCURSEL_: u32 = 0x130C;
const TCM_SETITEM: u32 = 0x133D;
const CB_ADDSTRING_: u32 = 0x143;
const CB_GETCURSEL_: u32 = 0x147;
const CB_SETCURSEL_: u32 = 0x14E;
const CB_RESETCONTENT_: u32 = 0x14B;
const CBN_SELCHANGE_: u32 = 1;
const LB_ADDSTRING_: u32 = 0x180;
const LB_RESETCONTENT_: u32 = 0x184;
const LB_GETCURSEL_: u32 = 0x188;

const N_DISPINFO: u32 = (-177i32) as u32;
const N_CHANGED: u32 = (-101i32) as u32;
const N_COLUMN: u32 = (-108i32) as u32;
const N_DBLCLK: u32 = (-3i32) as u32;
const N_RETURN: u32 = (-4i32) as u32;
const N_RCLICK: u32 = (-5i32) as u32;
const N_CUSTOMDRAW: u32 = (-12i32) as u32;
const N_TABCHANGE: u32 = (-551i32) as u32;

const ID_TAB: isize = 100;
const ID_REC_LIST: isize = 110;
const ID_REC_FILTER: isize = 111;
const ID_REC_NOISE: isize = 112;
const ID_REC_OPEN: isize = 113;
const ID_REC_RESTORE: isize = 114;
const ID_REC_PUTBACK: isize = 115;
const ID_REC_PROJ: isize = 116;
const ID_REC_PREVIEW: isize = 117;
const ID_REC_KEEP: isize = 118;
const ID_FILE_LIST: isize = 120;
const ID_FILE_FILTER: isize = 121;
const ID_FILE_MISSING: isize = 122;
const ID_VER_LIST: isize = 123;
const ID_FILE_MODE: isize = 124;
const ID_FILE_FIND: isize = 125;
const ID_FILE_COPY: isize = 126;
const ID_FILE_SAVE: isize = 127;
const ID_FILE_VIEW: isize = 128;
const ID_CHAT_LIST: isize = 130;
const ID_CHAT_FILTER: isize = 131;
const ID_CHAT_SUB: isize = 132;
const ID_CHAT_TOOLS: isize = 133;
const ID_CHAT_THINK: isize = 134;
const ID_CHAT_FIND: isize = 135;
const ID_CHAT_COPY: isize = 136;
const ID_CHAT_EXPORT: isize = 137;
const ID_CHAT_VIEW: isize = 138;
const ID_CHAT_REDACT: isize = 139;
const ID_CHAT_PREV: isize = 160;
const ID_CHAT_NEXT: isize = 161;
const ID_CHAT_RESUME: isize = 162;
const ID_CHAT_CONTINUE: isize = 163;
const ID_INTRO_START: isize = 140;
const ID_INTRO_VAULT: isize = 141;
const ID_INTRO_BG: isize = 142;
const ID_INTRO_AUDIT: isize = 143;
const ID_ADD: isize = 150;
const ID_RESCAN: isize = 151;
const ID_HELP: isize = 152;
const ID_STATUS: isize = 153;
const ID_PROJ: isize = 154;
const ID_CHAT_DAYS: isize = 155;
const ID_INTRO_BAR: isize = 156;
const ID_FIND_Q: isize = 170;
const ID_FIND_GO: isize = 171;
const ID_FIND_TOOLS: isize = 172;
const ID_FIND_LIST: isize = 173;
const ID_FIND_VIEW: isize = 174;
const ID_FIND_OPEN: isize = 175;
const ID_FIND_PROMPTS: isize = 176;
const ID_FIND_COPY: isize = 177;
const ID_SET_VAULT: isize = 180;
const ID_SET_DIR_CHANGE: isize = 181;
const ID_SET_DIR_OPEN: isize = 182;
const ID_SET_AG0: isize = 300;
const ID_SET_INTERVAL: isize = 186;
const ID_SET_BACKUP: isize = 187;
const ID_SET_AUTOSTART: isize = 188;
const ID_SET_TRAYCLOSE: isize = 189;
const ID_SET_NOTIFY: isize = 190;
const ID_SET_REDACT: isize = 191;
const ID_SET_NOISE: isize = 192;
const ID_SET_DATA: isize = 193;
const ID_SET_SOURCES: isize = 194;
const ID_SET_ADD: isize = 195;
const ID_SET_REMOVE: isize = 196;
const ID_SET_INTRO: isize = 197;
const ID_SET_UPDATE_AUTO: isize = 198;
const ID_SET_UPDATE_NOW: isize = 199;

const MENU_OPEN: u32 = 1;
const MENU_BACKUP: u32 = 2;
const MENU_VAULT: u32 = 3;
const MENU_QUIT: u32 = 4;

// A page's number is its tab's position plus one. Chats comes first: it is what the app is opened for most
// days, while Recover is for the day something has gone missing.
const PAGE_INTRO: usize = 0;
const PAGE_CHAT: usize = 1;
const PAGE_FILE: usize = 2;
const PAGE_REC: usize = 3;
const PAGE_FIND: usize = 4;
const PAGE_SET: usize = 5;
const PAGES: usize = 6;

const TAG_NONE: u32 = u32::MAX;
const TAG_FILE: u32 = 0x4000_0000;
/// The line under a chat's file list that shows or hides the rest of it.
const TAG_MORE: u32 = 0x2000_0000;

const C_EXACT: u32 = 0x0000_8000;
const C_REPLAYED: u32 = 0x0090_6000;
const C_PARTIAL: u32 = 0x0000_00C0;

#[derive(Clone, Copy, Default)]
struct Sort {
    col: i32,
    desc: bool,
}

/// One row of the project list on the Recover page. `id` is None for "All projects".
#[derive(Clone, Copy)]
struct ProjRow {
    id: Option<u32>,
    files: usize,
    whole: usize,
    last: i64,
    /// Files missing from a folder that still exists. Zero means the whole project folder is gone.
    here: usize,
}

/// Window and GDI handles. All of them are plain pointers or numbers, so zero is a valid start.
#[derive(Clone, Copy)]
struct Ctl {
    hwnd: HWND,
    dpi: i32,
    font: HFONT,
    bold: HFONT,
    big: HFONT,
    mono: HFONT,
    face: HBRUSH,
    icon: HICON,
    small_icon: HICON,
    tab: HWND,
    status: HWND,
    intro_audit: HWND,
    intro_vault: HWND,
    intro_bg: HWND,
    start: HWND,
    rec_headline: HWND,
    rec_note: HWND,
    rec_keep: HWND,
    rec_lbl_filter: HWND,
    rec_filter: HWND,
    rec_noise: HWND,
    rec_proj: HWND,
    proj_lbl: HWND,
    proj_box: HWND,
    chat_days: HWND,
    chat_days_info: HWND,
    intro_bar: HWND,
    rec_list: HWND,
    rec_info: HWND,
    rec_preview: HWND,
    rec_selected: HWND,
    rec_open: HWND,
    rec_restore: HWND,
    rec_putback: HWND,
    file_lbl_filter: HWND,
    file_filter: HWND,
    file_missing: HWND,
    file_list: HWND,
    file_path: HWND,
    ver_list: HWND,
    file_lbl_show: HWND,
    file_mode: HWND,
    file_lbl_find: HWND,
    file_find: HWND,
    file_copy: HWND,
    file_save: HWND,
    file_view: HWND,
    chat_lbl_filter: HWND,
    chat_filter: HWND,
    chat_sub: HWND,
    chat_list: HWND,
    chat_tools: HWND,
    chat_think: HWND,
    chat_redact: HWND,
    chat_lbl_find: HWND,
    chat_find: HWND,
    chat_prev: HWND,
    chat_next: HWND,
    chat_info: HWND,
    chat_resume: HWND,
    chat_continue: HWND,
    chat_copy: HWND,
    chat_export: HWND,
    chat_view: HWND,
    find_lbl: HWND,
    find_q: HWND,
    find_tools: HWND,
    find_prompts: HWND,
    find_copy: HWND,
    find_go: HWND,
    find_info: HWND,
    find_open: HWND,
    find_list: HWND,
    find_view: HWND,
    set_vault: HWND,
    set_vault_note: HWND,
    set_lbl_dir: HWND,
    set_dir: HWND,
    set_dir_change: HWND,
    set_dir_open: HWND,
    set_lbl_agents: HWND,
    set_agents: [HWND; agents::COUNT],
    set_lbl_interval: HWND,
    set_interval: HWND,
    set_backup: HWND,
    set_vault_status: HWND,
    set_autostart: HWND,
    set_trayclose: HWND,
    set_notify: HWND,
    set_redact: HWND,
    set_noise: HWND,
    set_data_note: HWND,
    set_data: HWND,
    set_update_auto: HWND,
    set_update_now: HWND,
    set_update_note: HWND,
    set_intro: HWND,
    set_sources: HWND,
    set_add: HWND,
    set_remove: HWND,
}

impl Default for Ctl {
    fn default() -> Self {
        unsafe { std::mem::zeroed() }
    }
}

#[derive(Default)]
struct App {
    c: Ctl,
    warn: bool,
    chat_cols: usize,
    pages: [Vec<HWND>; PAGES],
    page: usize,
    bottom: Vec<HWND>,
    colors: Vec<(HWND, u32)>,
    flex: Vec<(HWND, usize, i32)>,
    intro_items: Vec<(HWND, (i32, i32, i32, i32))>,
    rec_legend: Vec<HWND>,
    set_groups: Vec<HWND>,
    ix: Option<Arc<Index>>,
    path_ix: HashMap<String, u32>,
    scanning: bool,
    rescan_after: bool,
    projs: Vec<ProjRow>,
    /// The project every tab is limited to, if one is chosen: its id in the index, and its folder, which
    /// finds it again after a rescan numbers the projects anew.
    proj_sel: Option<u32>,
    /// Which chats are in the chosen project, for the index it was worked out on: kept, because the chat
    /// filter asks on every key typed and finding a project's folders reads the disk.
    held: Option<(std::sync::Weak<Index>, u32, Arc<Vec<bool>>)>,
    proj_root: Option<String>,
    /// The project each row of the project box stands for.
    proj_items: Vec<Option<u32>>,
    /// Whether Search has been run, so a change of project runs it again.
    searched: bool,
    /// Chats per local day (days since 1970) for the grid on the Chats tab, the most a day has at the
    /// middle shade, the day the filter names, and the day under the mouse.
    day_counts: HashMap<i64, u32>,
    day_k: u32,
    day_chosen: Option<i64>,
    day_hover: Option<i64>,
    /// Bytes of conversation, and of all the logs, for the bar on the first page.
    bar: (u64, u64),
    rec: Vec<u32>,
    files: Vec<u32>,
    chats: Vec<u32>,
    versions: Vec<Version>,
    blocks: Vec<Block>,
    /// The chat `blocks` belong to. While another one loads, it is not the current chat.
    blocks_for: Option<u32>,
    anchors: Vec<usize>,
    chat_jump: Option<u64>,
    /// Whether the open chat's file list is shown in full.
    chat_files_open: bool,
    /// Tool calls in the open chat whose output is shown although Tool details is off, by block.
    open_calls: std::collections::HashSet<u32>,
    hits: Vec<Hit>,
    find_terms: Vec<String>,
    find_blocks: Vec<Block>,
    find_session: Option<u32>,
    /// The match to show once its chat has been read: its block, or its turn when only that is known.
    find_pending: Option<(u32, u32)>,
    find_gen: u32,
    search_gen: Arc<AtomicU32>,
    rec_sort: Sort,
    file_sort: Sort,
    chat_sort: Sort,
    gen: u32,
    chat_gen: u32,
    preview_gen: u32,
    sel_pending: [bool; 6],
    current_file: Option<u32>,
    current_chat: Option<u32>,
    busy_restore: bool,
    busy_vault: bool,
    vault_report: Option<vault::Report>,
    tray_on: bool,
    taskbar_created: u32,
    redactor: Option<Redactor>,
    /// A newer release that a check found, and whether a check is running now.
    update_found: Option<update::Release>,
    busy_update: bool,
    /// When this run of the app last tried a check, so one that failed is not retried at every rescan.
    update_tried: i64,
    /// The parts of the status bar's text, each with the page a click on it opens (0 for none).
    status_parts: Vec<(String, usize)>,
}

impl std::ops::Deref for App {
    type Target = Ctl;
    fn deref(&self) -> &Ctl {
        &self.c
    }
}

impl std::ops::DerefMut for App {
    fn deref_mut(&mut self) -> &mut Ctl {
        &mut self.c
    }
}

static mut APP: *mut App = null_mut();

unsafe fn app<'a>() -> &'a mut App {
    &mut *APP
}

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn lo(v: isize) -> i32 {
    (v & 0xffff) as i16 as i32
}
fn hi(v: isize) -> i32 {
    ((v >> 16) & 0xffff) as i16 as i32
}

impl App {
    fn s(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }
    fn redact(&self, t: &str) -> String {
        match &self.redactor {
            Some(r) => r.clean(t).0,
            None => t.to_string(),
        }
    }
}

unsafe fn make_font(name: &str, pt: i32, dpi: i32, weight: i32) -> HFONT {
    let n = w(name);
    CreateFontW(-(pt * dpi / 72), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, n.as_ptr())
}

// ---------------------------------------------------------------- controls

// One argument for each CreateWindowExW parameter that differs between controls.
#[allow(clippy::too_many_arguments)]
unsafe fn child(a: &mut App, page: Option<usize>, ex: u32, class: &str, text: &str, style: u32, id: isize, font: HFONT) -> HWND {
    let (c, t) = (w(class), w(text));
    // Every control clips its siblings, and the tab control sits at the bottom of the z-order (see build),
    // so the tab control can never paint over a button or a list.
    let h = CreateWindowExW(
        ex,
        c.as_ptr(),
        t.as_ptr(),
        WS_CHILD | WS_CLIPSIBLINGS | style,
        0,
        0,
        0,
        0,
        a.hwnd,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    SendMessageW(h, WM_SETFONT, font as usize, 1);
    if let Some(p) = page {
        a.pages[p].push(h);
    }
    h
}

unsafe fn label(a: &mut App, p: usize, t: &str) -> HWND {
    let f = a.font;
    child(a, Some(p), 0, "STATIC", t, SS_NOPREFIX, 0, f)
}

unsafe fn button(a: &mut App, p: Option<usize>, t: &str, id: isize) -> HWND {
    let f = a.font;
    child(a, p, 0, "BUTTON", t, WS_TABSTOP | BS_PUSHBUTTON as u32, id, f)
}

unsafe fn check(a: &mut App, p: usize, t: &str, id: isize) -> HWND {
    let f = a.font;
    child(a, Some(p), 0, "BUTTON", t, WS_TABSTOP | BS_AUTOCHECKBOX as u32, id, f)
}

unsafe fn edit(a: &mut App, p: usize, id: isize) -> HWND {
    let f = a.font;
    child(a, Some(p), WS_EX_CLIENTEDGE, "EDIT", "", WS_TABSTOP | ES_AUTOHSCROLL as u32, id, f)
}

unsafe fn group(a: &mut App, p: usize, t: &str) -> HWND {
    let f = a.bold;
    let g = child(a, Some(p), 0, "BUTTON", t, BS_GROUPBOX_, 0, f);
    let old = SetWindowLongPtrW(g, GWLP_WNDPROC, group_proc as *const () as isize);
    GROUP_PROC.store(old, Ordering::Relaxed);
    a.set_groups.push(g);
    g
}

/// The window procedure of the system's group boxes, which `group_proc` hands everything else to.
static GROUP_PROC: AtomicIsize = AtomicIsize::new(0);

/// A group box draws only its frame and title, and the window clips its children, so nothing would paint
/// the inside of a group box: a control that moved within one would leave its old image behind. So each
/// group box clears its inside first. Group boxes clip their siblings and sit below them in the z-order
/// (see `build`), so this never paints over a control.
unsafe extern "system" fn group_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if m == WM_ERASEBKGND {
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(h, &mut rc);
        FillRect(wp as HDC, &rc, app().face);
        return 1;
    }
    // SAFETY: the value was returned by SetWindowLongPtrW(GWLP_WNDPROC) for a group box: a window procedure.
    let proc: WNDPROC = std::mem::transmute::<isize, WNDPROC>(GROUP_PROC.load(Ordering::Relaxed));
    CallWindowProcW(proc, h, m, wp, lp)
}

/// A virtual report list. A column width of 0 marks the one column that stretches with the window.
unsafe fn list(a: &mut App, p: usize, id: isize, single: bool, cols: &[(&str, i32)]) -> HWND {
    let f = a.font;
    let style = WS_TABSTOP | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS | if single { LVS_SINGLESEL } else { 0 };
    let h = child(a, Some(p), WS_EX_CLIENTEDGE, "SysListView32", "", style, id, f);
    SendMessageW(h, LVM_SETEXT, 0, (LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_LABELTIP) as isize);
    let mut fixed = 0;
    for (i, (t, width)) in cols.iter().enumerate() {
        let mut text = w(t);
        let mut c: LVCOLUMNW = std::mem::zeroed();
        c.mask = LVCF_TEXT | LVCF_WIDTH | LVCF_SUBITEM;
        c.pszText = text.as_mut_ptr();
        c.cx = a.s(if *width == 0 { 120 } else { *width });
        c.iSubItem = i as i32;
        SendMessageW(h, LVM_INSERTCOLUMN, i, &c as *const _ as isize);
        fixed += width;
    }
    if let Some(flex) = cols.iter().position(|c| c.1 == 0) {
        a.flex.push((h, flex, fixed));
    }
    h
}

unsafe fn combo(a: &mut App, p: usize, id: isize, items: &[&str]) -> HWND {
    let f = a.font;
    let h = child(a, Some(p), 0, "COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST_, id, f);
    for i in items {
        SendMessageW(h, CB_ADDSTRING_, 0, w(i).as_ptr() as isize);
    }
    SendMessageW(h, CB_SETCURSEL_, 0, 0);
    h
}

unsafe fn colored(a: &mut App, h: HWND, c: u32) -> HWND {
    a.colors.push((h, c));
    h
}

// ---------------------------------------------------------------- build

unsafe fn build(a: &mut App) {
    let (f, bold, big) = (a.font, a.bold, a.big);
    let tab = child(a, None, 0, "SysTabControl32", "", WS_TABSTOP, ID_TAB, f);
    a.tab = tab;
    for (i, t) in ["Chats", "Files", "Recover", "Search", "Settings"].iter().enumerate() {
        let mut text = w(t);
        let mut it: TCITEMW = std::mem::zeroed();
        it.mask = TCIF_TEXT;
        it.pszText = text.as_mut_ptr();
        SendMessageW(tab, TCM_INSERTITEM, i, &it as *const _ as isize);
    }

    // Intro: a plain first-run page on an 860x466 board that stays centred.
    let p = PAGE_INTRO;
    let mut items: Vec<(HWND, (i32, i32, i32, i32))> = Vec::new();
    let h = child(a, Some(p), 0, "STATIC", "Transcript Toolkit", 0, 0, big);
    items.push((h, (70, 26, 720, 24)));
    let h = label(
        a,
        p,
        "Reads the transcripts that coding agents keep on this PC: Claude Code, Codex, Cursor, Gemini CLI, Copilot CLI, VS Code Copilot Chat,\nCline, Roo Code, Kilo Code, Qwen Code, Pi and Antigravity.",
    );
    items.push((h, (70, 50, 720, 30)));
    let h = child(a, Some(p), 0, "STATIC", "", SS_ETCHEDHORZ, 0, f);
    items.push((h, (70, 84, 720, 2)));
    // The same account `ttk` prints: what is here, how old, what is about to be deleted.
    let mono = a.mono;
    a.intro_audit = tv::create_fitted(a.hwnd, ID_INTRO_AUDIT, mono);
    let v = a.intro_audit;
    a.pages[p].push(v);
    items.push((v, (70, 94, 720, 196)));
    // What the logs hold, as a bar: the same split as the Signal row.
    a.intro_bar = child(a, Some(p), 0, "STATIC", "", 0, ID_INTRO_BAR, f);
    subclass(a.intro_bar, bar_proc);
    items.push((a.intro_bar, (70, 298, 720, 18)));
    a.intro_vault = check(a, p, "Keep copies of all transcripts in the vault (mostly hard links, no extra disk space)", ID_INTRO_VAULT);
    items.push((a.intro_vault, (70, 330, 720, 20)));
    a.intro_bg = check(a, p, "Start with Windows and update the vault in the background", ID_INTRO_BG);
    items.push((a.intro_bg, (70, 352, 720, 20)));
    let h = label(a, p, "Both options are also in Settings.");
    items.push((h, (88, 374, 600, 16)));
    let h = child(a, Some(p), 0, "STATIC", "", SS_ETCHEDHORZ, 0, f);
    items.push((h, (70, 406, 720, 2)));
    let h = label(a, p, "Transcripts are opened read-only and never leave this PC.");
    items.push((h, (70, 424, 560, 16)));
    let st = child(a, Some(p), 0, "BUTTON", "Continue", WS_TABSTOP | BS_DEFPUSHBUTTON as u32, ID_INTRO_START, f);
    a.start = st;
    items.push((st, (690, 418, 100, 26)));
    a.intro_items = items;

    // Recover
    let p = PAGE_REC;
    a.rec_headline = child(a, Some(p), 0, "STATIC", "Scanning...", SS_NOPREFIX, 0, bold);
    a.rec_note = label(a, p, "");
    a.rec_keep = button(a, Some(p), "Turn on vault", ID_REC_KEEP);
    a.rec_lbl_filter = label(a, p, "Filter:");
    a.rec_filter = edit(a, p, ID_REC_FILTER);
    a.rec_noise = check(a, p, "Show temporary files", ID_REC_NOISE);
    a.rec_proj = list(a, p, ID_REC_PROJ, true, &[("Project", 0), ("Files", 48)]);
    a.rec_list =
        list(a, p, ID_REC_LIST, false, &[("File", 160), ("Folder", 0), ("Agent", 70), ("Last seen", 100), ("Quality", 86), ("Status", 96)]);
    a.rec_info = child(a, Some(p), 0, "STATIC", "", SS_NOPREFIX | SS_ENDELLIPSIS, 0, bold);
    let mono = a.mono;
    a.rec_preview = tv::create(a.hwnd, ID_REC_PREVIEW, 0, 0, 0, 0, mono);
    let v = a.rec_preview;
    a.pages[p].push(v);
    for (word, c, t) in [
        ("exact", C_EXACT, "full content in log"),
        ("reconstructed", C_REPLAYED, "rebuilt from logged edits"),
        ("partial", C_PARTIAL, "incomplete, saved as .partial"),
    ] {
        let h = child(a, Some(p), 0, "STATIC", word, 0, 0, bold);
        colored(a, h, c);
        a.rec_legend.push(h);
        let h = label(a, p, t);
        a.rec_legend.push(h);
    }
    a.rec_selected = label(a, p, "");
    a.rec_open = button(a, Some(p), "Show versions", ID_REC_OPEN);
    a.rec_restore = button(a, Some(p), "Restore to folder...", ID_REC_RESTORE);
    a.rec_putback = button(a, Some(p), "Restore to original location", ID_REC_PUTBACK);

    // Files
    let p = PAGE_FILE;
    a.file_lbl_filter = label(a, p, "Filter:");
    a.file_filter = edit(a, p, ID_FILE_FILTER);
    a.file_missing = check(a, p, "Missing files only", ID_FILE_MISSING);
    a.file_list = list(a, p, ID_FILE_LIST, true, &[("File", 0), ("Touched", 56), ("On disk", 52)]);
    a.file_path = child(a, Some(p), 0, "STATIC", "No file selected.", SS_NOPREFIX | SS_PATHELLIPSIS, 0, bold);
    a.ver_list = list(a, p, ID_VER_LIST, true, &[("When", 100), ("Agent", 70), ("Action", 128), ("Quality", 86), ("Chat", 0)]);
    a.file_lbl_show = label(a, p, "Show:");
    a.file_mode = combo(a, p, ID_FILE_MODE, &["Selected version", "Changes from previous version", "Changes compared to disk"]);
    a.file_lbl_find = label(a, p, "Find:");
    a.file_find = edit(a, p, ID_FILE_FIND);
    a.file_copy = button(a, Some(p), "Copy", ID_FILE_COPY);
    a.file_save = button(a, Some(p), "Save as...", ID_FILE_SAVE);
    a.file_view = tv::create(a.hwnd, ID_FILE_VIEW, 0, 0, 0, 0, mono);
    let v = a.file_view;
    a.pages[p].push(v);

    // Chats
    let p = PAGE_CHAT;
    a.chat_lbl_filter = label(a, p, "Filter:");
    a.chat_filter = edit(a, p, ID_CHAT_FILTER);
    a.chat_sub = check(a, p, "Show subagent chats", ID_CHAT_SUB);
    // SS_NOTIFY: without it a static control lets the mouse through to the window behind.
    a.chat_days = child(a, Some(p), 0, "STATIC", "", SS_NOTIFY, ID_CHAT_DAYS, f);
    subclass(a.chat_days, days_proc);
    a.chat_days_info = child(a, Some(p), 0, "STATIC", DAYS_HINT, SS_NOPREFIX | SS_ENDELLIPSIS | SS_RIGHT_, 0, f);
    a.chat_list = list(a, p, ID_CHAT_LIST, true, &[("Chat", 0), ("Project", 76), ("Agent", 70), ("Date", 44)]);
    a.chat_tools = check(a, p, "Tool details", ID_CHAT_TOOLS);
    a.chat_think = check(a, p, "Thinking", ID_CHAT_THINK);
    a.chat_redact = check(a, p, "Hide secrets", ID_CHAT_REDACT);
    a.chat_lbl_find = label(a, p, "Find:");
    a.chat_find = edit(a, p, ID_CHAT_FIND);
    a.chat_prev = button(a, Some(p), "< Prompt", ID_CHAT_PREV);
    a.chat_next = button(a, Some(p), "Prompt >", ID_CHAT_NEXT);
    a.chat_info = child(a, Some(p), 0, "STATIC", "", SS_NOPREFIX | SS_ENDELLIPSIS, 0, f);
    a.chat_continue = button(a, Some(p), "Continue...", ID_CHAT_CONTINUE);
    a.chat_resume = button(a, Some(p), "Resume", ID_CHAT_RESUME);
    a.chat_copy = button(a, Some(p), "Copy", ID_CHAT_COPY);
    a.chat_export = button(a, Some(p), "Export...", ID_CHAT_EXPORT);
    a.chat_view = tv::create(a.hwnd, ID_CHAT_VIEW, 0, 0, 0, 0, mono);
    let v = a.chat_view;
    a.pages[p].push(v);

    // Search
    let p = PAGE_FIND;
    a.find_lbl = label(a, p, "Search:");
    a.find_q = edit(a, p, ID_FIND_Q);
    a.find_tools = check(a, p, "Include tool output", ID_FIND_TOOLS);
    a.find_go = child(a, Some(p), 0, "BUTTON", "Search", WS_TABSTOP | BS_PUSHBUTTON as u32, ID_FIND_GO, bold);
    a.find_info = child(
        a,
        Some(p),
        0,
        "STATIC",
        "All words must appear in the same message. Use quotes for phrases.",
        SS_NOPREFIX | SS_ENDELLIPSIS,
        0,
        f,
    );
    a.find_open = button(a, Some(p), "Open in Chats", ID_FIND_OPEN);
    a.find_copy = button(a, Some(p), "Copy", ID_FIND_COPY);
    a.find_prompts = check(a, p, "Only my prompts", ID_FIND_PROMPTS);
    a.find_list = list(a, p, ID_FIND_LIST, true, &[("When", 100), ("Agent", 70), ("Chat", 190), ("Match", 0)]);
    a.find_view = tv::create(a.hwnd, ID_FIND_VIEW, 0, 0, 0, 0, mono);
    let v = a.find_view;
    a.pages[p].push(v);

    // Settings
    let p = PAGE_SET;
    group(a, p, "Vault");
    a.set_vault = check(a, p, "Keep copies of all transcripts", ID_SET_VAULT);
    a.set_vault_note = label(a, p, "");
    a.set_lbl_dir = label(a, p, "Folder:");
    a.set_dir = child(a, Some(p), WS_EX_CLIENTEDGE, "EDIT", "", ES_AUTOHSCROLL as u32 | ES_READONLY_, 0, f);
    a.set_dir_change = button(a, Some(p), "Change...", ID_SET_DIR_CHANGE);
    a.set_dir_open = button(a, Some(p), "Open", ID_SET_DIR_OPEN);
    a.set_lbl_agents = label(a, p, "Agents:");
    for (i, ag) in agents::ALL.iter().enumerate() {
        a.set_agents[i] = check(a, p, ag.product, ID_SET_AG0 + i as isize);
    }
    a.set_lbl_interval = label(a, p, "Update every:");
    a.set_interval = combo(a, p, ID_SET_INTERVAL, &["5 minutes", "15 minutes", "hour", "6 hours", "day"]);
    a.set_backup = button(a, Some(p), "Update now", ID_SET_BACKUP);
    a.set_vault_status = label(a, p, "");
    group(a, p, "Background");
    a.set_autostart = check(a, p, "Start with Windows (runs in the notification area)", ID_SET_AUTOSTART);
    a.set_trayclose = check(a, p, "Keep running in the notification area when closed", ID_SET_TRAYCLOSE);
    a.set_notify = check(a, p, "Notify when an agent deletes a transcript that is in the vault", ID_SET_NOTIFY);
    group(a, p, "General");
    a.set_redact = check(a, p, "Hide secrets by default (also applies to copy and export)", ID_SET_REDACT);
    a.set_noise = check(a, p, "Show temporary files in Recover", ID_SET_NOISE);
    a.set_data_note = label(a, p, "");
    a.set_update_auto = check(a, p, "Check for a new version once a week", ID_SET_UPDATE_AUTO);
    a.set_update_now = button(a, Some(p), "Check now", ID_SET_UPDATE_NOW);
    a.set_update_note = label(a, p, "");
    a.set_data = button(a, Some(p), "Open data folder", ID_SET_DATA);
    a.set_intro = button(a, Some(p), "Show intro", ID_SET_INTRO);
    group(a, p, "Sources");
    a.set_sources = child(a, Some(p), WS_EX_CLIENTEDGE, "LISTBOX", "", WS_TABSTOP | WS_VSCROLL | LBS_NOTIFY_ | 0x0100, ID_SET_SOURCES, f);
    a.set_add = button(a, Some(p), "Add folder...", ID_SET_ADD);
    a.set_remove = button(a, Some(p), "Remove", ID_SET_REMOVE);

    // The project filter, shared by every tab that lists chats or files. It sits at the right of the tab row.
    a.proj_lbl = child(a, None, 0, "STATIC", "Project:", SS_NOPREFIX, 0, f);
    a.proj_box = child(a, None, 0, "COMBOBOX", "", WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST_, ID_PROJ, f);

    // Bottom bar, shared by all pages.
    a.status = child(a, None, WS_EX_STATICEDGE, "STATIC", "Ready", WS_VISIBLE | SS_NOPREFIX | SS_ENDELLIPSIS | SS_NOTIFY, ID_STATUS, f);
    for (t, id) in [("Add folder...", ID_ADD), ("Rescan", ID_RESCAN), ("?", ID_HELP)] {
        let b = button(a, None, t, id);
        ShowWindow(b, SW_SHOW);
        a.bottom.push(b);
    }
    // Containers go to the bottom of the z-order so they never paint over the controls inside them.
    for g in a.set_groups.clone().into_iter().chain([tab]) {
        SetWindowPos(g, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

// ---------------------------------------------------------------- layout

unsafe fn mv(h: HWND, x: i32, y: i32, cw: i32, ch: i32) {
    let a = app();
    MoveWindow(h, a.s(x), a.s(y), a.s(cw.max(0)), a.s(ch.max(0)), 1);
}

unsafe fn client_size() -> (i32, i32) {
    let a = app();
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(a.hwnd, &mut rc);
    (rc.right * 96 / a.dpi, rc.bottom * 96 / a.dpi)
}

unsafe fn layout() {
    let a = app();
    let (cw, ch) = client_size();
    if cw < 200 || ch < 200 {
        return;
    }
    mv(a.tab, 8, CAPTION + 6, cw - 16, ch - CAPTION - 40);
    mv(a.proj_lbl, cw - 336, CAPTION + 9, 50, 16);
    mv(a.proj_box, cw - 284, CAPTION + 5, 272, 320);
    mv(a.status, 8, ch - 30, cw - 252, 22);
    for (i, (x, bw)) in [(cw - 236, 96), (cw - 136, 72), (cw - 60, 52)].iter().enumerate() {
        mv(a.bottom[i], *x, ch - 31, *bw, 24);
    }
    let (x0, y0, x1, y1) = (16, 56, cw - 16, ch - 44);

    // Intro
    let (ox, oy) = (((cw - 860) / 2).max(0), ((ch - 466) / 2).max(0));
    for (h, r) in a.intro_items.clone() {
        mv(h, r.0 + ox, r.1 + oy, r.2, r.3);
    }

    // Recover
    let warn = a.warn;
    mv(a.rec_headline, x0, y0 + 2, x1 - x0, 16);
    mv(a.rec_note, x0, y0 + 24, x1 - x0 - 120, 16);
    mv(a.rec_keep, x1 - 110, y0 + 20, 110, 24);
    let fy = if warn { y0 + 50 } else { y0 + 24 };
    mv(a.rec_lbl_filter, x0, fy + 3, 34, 16);
    mv(a.rec_filter, x0 + 36, fy, 250, 22);
    mv(a.rec_noise, x0 + 300, fy + 1, 260, 20);
    let by = fy + 28;
    let bh = y1 - 54 - by;
    let pw = ((x1 - x0) / 4).clamp(190, 300);
    mv(a.rec_proj, x0, by, pw, bh);
    let rx = x0 + pw + 8;
    let rw = x1 - rx;
    let lh = (bh * 52 / 100).max(120);
    mv(a.rec_list, rx, by, rw, lh);
    mv(a.rec_info, rx, by + lh + 5, rw, 16);
    mv(a.rec_preview, rx, by + lh + 24, rw, bh - lh - 24);
    let ly = y1 - 48;
    let mut lx = x0;
    for (i, wd) in [36, 120, 84, 140, 44, 170].iter().enumerate() {
        mv(a.rec_legend[i], lx, ly, *wd, 16);
        lx += wd + if i % 2 == 1 { 18 } else { 2 };
    }
    mv(a.rec_selected, x0, y1 - 22, 260, 16);
    mv(a.rec_open, x1 - 440, y1 - 27, 100, 26);
    mv(a.rec_restore, x1 - 334, y1 - 27, 140, 26);
    mv(a.rec_putback, x1 - 188, y1 - 27, 188, 26);

    // Files
    let lw = ((x1 - x0) * 34 / 100).clamp(280, 440);
    let rx = x0 + lw + 8;
    let rw = x1 - rx;
    mv(a.file_lbl_filter, x0, y0 + 3, 34, 16);
    mv(a.file_filter, x0 + 36, y0, lw - 36, 22);
    mv(a.file_missing, x0, y0 + 25, lw, 20);
    mv(a.file_list, x0, y0 + 48, lw, y1 - y0 - 48);
    mv(a.file_path, rx, y0 + 3, rw, 16);
    mv(a.ver_list, rx, y0 + 22, rw, 110);
    mv(a.file_lbl_show, rx, y0 + 143, 32, 16);
    mv(a.file_mode, rx + 34, y0 + 139, 196, 200);
    mv(a.file_lbl_find, rx + 240, y0 + 143, 30, 16);
    mv(a.file_find, rx + 270, y0 + 139, (rw - 270 - 160).max(60), 22);
    mv(a.file_copy, x1 - 150, y0 + 138, 62, 24);
    mv(a.file_save, x1 - 84, y0 + 138, 84, 24);
    mv(a.file_view, rx, y0 + 168, rw, y1 - y0 - 168);

    // Chats: titles need more room than file names.
    let lw = ((x1 - x0) * 38 / 100).clamp(300, 520);
    let rx = x0 + lw + 8;
    let rw = x1 - rx;
    mv(a.chat_lbl_filter, x0, y0 + 3, 34, 16);
    mv(a.chat_filter, x0 + 36, y0, lw - 36, 22);
    mv(a.chat_sub, x0, y0 + 25, 150, 20);
    mv(a.chat_days_info, x0 + 154, y0 + 28, lw - 154, 16);
    mv(a.chat_days, x0, y0 + 50, lw, 61);
    mv(a.chat_list, x0, y0 + 117, lw, y1 - y0 - 117);
    mv(a.chat_tools, rx, y0 + 1, 84, 20);
    mv(a.chat_think, rx + 88, y0 + 1, 70, 20);
    mv(a.chat_redact, rx + 162, y0 + 1, 92, 20);
    mv(a.chat_lbl_find, rx + 262, y0 + 3, 30, 16);
    mv(a.chat_find, rx + 292, y0, rw - 292, 22);
    mv(a.chat_prev, rx, y0 + 26, 72, 24);
    mv(a.chat_next, rx + 76, y0 + 26, 72, 24);
    // The prompt count only where it has room to be read: a few letters and an ellipsis say nothing.
    let info_w = rw - 156 - 332;
    mv(a.chat_info, rx + 156, y0 + 31, if info_w < 80 { 0 } else { info_w }, 16);
    mv(a.chat_continue, x1 - 324, y0 + 26, 90, 24);
    mv(a.chat_resume, x1 - 230, y0 + 26, 76, 24);
    mv(a.chat_copy, x1 - 150, y0 + 26, 62, 24);
    mv(a.chat_export, x1 - 84, y0 + 26, 84, 24);
    mv(a.chat_view, rx, y0 + 56, rw, y1 - y0 - 56);

    // Search
    mv(a.find_lbl, x0, y0 + 4, 44, 16);
    mv(a.find_q, x0 + 46, y0, x1 - x0 - 46 - 358, 22);
    mv(a.find_prompts, x1 - 350, y0 + 1, 124, 20);
    mv(a.find_tools, x1 - 222, y0 + 1, 136, 20);
    mv(a.find_go, x1 - 80, y0 - 1, 80, 25);
    mv(a.find_info, x0, y0 + 31, x1 - x0 - 190, 16);
    mv(a.find_copy, x1 - 178, y0 + 27, 62, 24);
    mv(a.find_open, x1 - 110, y0 + 27, 110, 24);
    let fl = ((y1 - y0 - 56) * 40 / 100).max(100);
    mv(a.find_list, x0, y0 + 56, x1 - x0, fl);
    mv(a.find_view, x0, y0 + 62 + fl, x1 - x0, y1 - y0 - 62 - fl);

    // Settings: two columns of group boxes.
    let gw = (x1 - x0 - 12) / 2;
    let (gx, hx) = (x0, x0 + gw + 12);
    let g = a.set_groups.clone();
    mv(a.set_vault, gx + 12, y0 + 16, gw - 24, 20);
    mv(a.set_vault_note, gx + 30, y0 + 38, gw - 42, 44);
    mv(a.set_lbl_dir, gx + 12, y0 + 92, 40, 16);
    mv(a.set_dir, gx + 54, y0 + 89, gw - 54 - 160, 22);
    mv(a.set_dir_change, gx + gw - 154, y0 + 88, 76, 24);
    mv(a.set_dir_open, gx + gw - 74, y0 + 88, 62, 24);
    mv(a.set_lbl_agents, gx + 12, y0 + 122, 40, 16);
    let (mut x, mut row) = (54, 0);
    for (i, ag) in agents::ALL.iter().enumerate() {
        let wd = 26 + 7 * ag.product.len() as i32;
        if x + wd > gw - 12 && x > 54 {
            (x, row) = (54, row + 1);
        }
        mv(a.set_agents[i], gx + x, y0 + 120 + row * 22, wd, 20);
        x += wd + 6;
    }
    // Everything under the checkboxes moves down by the rows they wrapped onto.
    let dy = row * 22;
    mv(g[0], gx, y0 - 4, gw, 236 + dy);
    mv(a.set_lbl_interval, gx + 12, y0 + 152 + dy, 70, 16);
    mv(a.set_interval, gx + 84, y0 + 148 + dy, 100, 200);
    mv(a.set_backup, gx + gw - 114, y0 + 147 + dy, 102, 25);
    mv(a.set_vault_status, gx + 12, y0 + 180 + dy, gw - 24, 46);
    mv(g[1], gx, y0 + 242 + dy, gw, 100);
    mv(a.set_autostart, gx + 12, y0 + 262 + dy, gw - 24, 20);
    mv(a.set_trayclose, gx + 12, y0 + 286 + dy, gw - 24, 20);
    mv(a.set_notify, gx + 12, y0 + 310 + dy, gw - 24, 20);
    mv(g[2], hx, y0 - 4, gw, 210);
    mv(a.set_redact, hx + 12, y0 + 16, gw - 24, 20);
    mv(a.set_noise, hx + 12, y0 + 40, gw - 24, 20);
    mv(a.set_data_note, hx + 12, y0 + 68, gw - 24, 44);
    mv(a.set_data, hx + 12, y0 + 112, 120, 24);
    mv(a.set_intro, hx + 138, y0 + 112, 90, 24);
    mv(a.set_update_auto, hx + 12, y0 + 146, gw - 24, 20);
    mv(a.set_update_now, hx + 12, y0 + 172, 90, 24);
    mv(a.set_update_note, hx + 110, y0 + 177, gw - 122, 16);
    let sy = y0 + 212;
    mv(g[3], hx, sy, gw, y1 - sy);
    mv(a.set_sources, hx + 12, sy + 20, gw - 24, y1 - sy - 62);
    mv(a.set_add, hx + 12, y1 - 36, 100, 24);
    mv(a.set_remove, hx + 118, y1 - 36, 76, 24);

    for (h, _, _) in a.flex.clone() {
        fit_columns(h);
    }
    // Controls inside a group box may have moved: have each group box clear and repaint its inside.
    for &g in &a.set_groups {
        InvalidateRect(g, null(), 1);
    }
    SetTimer(a.hwnd, TIMER_REWRAP, 150, None);
    InvalidateRect(a.hwnd, null(), 0);
}

/// Wrapped chat text depends on the pane width, so re-render once a resize has settled.
unsafe fn rewrap() {
    let a = app();
    KillTimer(a.hwnd, TIMER_REWRAP);
    let cols = tv::columns(a.chat_view);
    if cols == a.chat_cols {
        return;
    }
    a.chat_cols = cols;
    if a.current_chat.is_some() && !a.blocks.is_empty() {
        render_chat(true);
    }
    if let (Some(h), true) = (first_selected(a.find_list).and_then(|r| a.hits.get(r)), a.find_session.is_some()) {
        if Some(h.session) == a.find_session {
            render_find(h.block);
        }
    }
}

/// Stretches a list's flexible column to fill it exactly, leaving room for a scrollbar only when there is one.
unsafe fn fit_columns(h: HWND) {
    let a = app();
    let Some(&(_, col, fixed)) = a.flex.iter().find(|f| f.0 == h) else { return };
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    let bar = if GetWindowLongW(h, GWL_STYLE) as u32 & WS_VSCROLL != 0 { 0 } else { GetSystemMetrics(SM_CXVSCROLL) };
    let width = (rc.right - a.s(fixed) - bar - 1).max(a.s(80));
    SendMessageW(h, LVM_SETCOLUMNWIDTH_, col, width as isize);
}

unsafe fn show_page(p: usize) {
    let a = app();
    a.page = p;
    layout();
    for (i, hs) in a.pages.iter().enumerate() {
        for &h in hs {
            let on = i == p && !((h == a.rec_keep || h == a.rec_note) && !a.warn);
            ShowWindow(h, if on { SW_SHOW } else { SW_HIDE });
        }
    }
    ShowWindow(a.tab, if p == PAGE_INTRO { SW_HIDE } else { SW_SHOW });
    let shared = matches!(p, PAGE_CHAT | PAGE_FILE | PAGE_REC | PAGE_FIND);
    for h in [a.proj_lbl, a.proj_box] {
        ShowWindow(h, if shared { SW_SHOW } else { SW_HIDE });
    }
    if p != PAGE_INTRO {
        SendMessageW(a.tab, TCM_SETCURSEL_, p - 1, 0);
        let f = match p {
            PAGE_REC => a.rec_list,
            PAGE_FILE => a.file_list,
            PAGE_CHAT => a.chat_list,
            PAGE_FIND => a.find_q,
            _ => a.set_vault,
        };
        SetFocus(f);
        settings::update(|s| s.tab = p);
    } else {
        let s = settings::get();
        set_check(a.intro_vault, if s.intro_seen { s.vault } else { true });
        set_check(a.intro_bg, s.intro_seen && s.autostart);
        SetFocus(a.start);
    }
    if p == PAGE_SET {
        fill_settings();
    }
    layout();
}

// ---------------------------------------------------------------- small helpers

unsafe fn text_of(h: HWND) -> String {
    let n = GetWindowTextLengthW(h);
    let mut b = vec![0u16; n as usize + 1];
    let got = GetWindowTextW(h, b.as_mut_ptr(), n + 1);
    String::from_utf16_lossy(&b[..got as usize])
}

unsafe fn checked(h: HWND) -> bool {
    SendMessageW(h, BM_GETCHECK, 0, 0) == BST_CHECKED as isize
}

unsafe fn set_check(h: HWND, on: bool) {
    SendMessageW(h, BM_SETCHECK, if on { BST_CHECKED as usize } else { 0 }, 0);
}

unsafe fn set_text(h: HWND, t: &str) {
    SetWindowTextW(h, w(t).as_ptr());
}

unsafe fn status(t: &str) {
    let a = app();
    a.status_parts.clear();
    set_text(a.status, t);
}

const STATUS_SEP: &str = "  |  ";

/// Which part a point `x` from the left edge falls in, given the parts' widths in order.
fn part_at(widths: &[i32], x: i32) -> Option<usize> {
    let mut end = 0;
    for (i, w) in widths.iter().enumerate() {
        end += w;
        if x < end {
            return Some(i);
        }
    }
    None
}

/// The page that the part of the status bar under the mouse, where the message being handled happened,
/// opens, or 0.
unsafe fn status_target() -> usize {
    let a = app();
    if a.status_parts.is_empty() {
        return 0;
    }
    let at = GetMessagePos();
    let mut pt = POINT { x: (at & 0xffff) as i16 as i32, y: (at >> 16) as i16 as i32 };
    ScreenToClient(a.status, &mut pt);
    let dc = GetDC(a.status);
    let old = SelectObject(dc, SendMessageW(a.status, WM_GETFONT, 0, 0) as HGDIOBJ);
    let widths: Vec<i32> = a
        .status_parts
        .iter()
        .enumerate()
        .map(|(i, (text, _))| {
            // A separator counts as part of what follows it.
            let piece: Vec<u16> = if i == 0 { text.clone() } else { format!("{STATUS_SEP}{text}") }.encode_utf16().collect();
            let mut size = SIZE { cx: 0, cy: 0 };
            GetTextExtentPoint32W(dc, piece.as_ptr(), piece.len() as i32, &mut size);
            size.cx
        })
        .collect();
    SelectObject(dc, old);
    ReleaseDC(a.status, dc);
    part_at(&widths, pt.x).map(|i| a.status_parts[i].1).unwrap_or(0)
}

fn commas(n: usize) -> String {
    let s = n.to_string();
    let mut o = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            o.push(',');
        }
        o.push(c);
    }
    o
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", commas(n), if n == 1 { one } else { many })
}

/// (year, month, day, hour, minute) in UTC: the date of a day number, not a moment on the clock.
fn civil(ms: i64) -> (i64, i64, i64, i64, i64) {
    ttk_core::when::civil_utc(ms)
}

fn when(ms: i64) -> String {
    if ms <= 0 {
        return "-".to_string();
    }
    let (y, m, d, h, min) = ttk_core::when::civil(ms);
    format!("{y:04}-{m:02}-{d:02} {h:02}:{min:02}")
}

fn date(ms: i64) -> String {
    let (_, m, d, _, _) = ttk_core::when::civil(ms);
    format!("{m:02}-{d:02}")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn matches(hay: &str, terms: &[String]) -> bool {
    terms.iter().all(|t| hay.contains(t.as_str()))
}

fn terms(s: &str) -> Vec<String> {
    s.to_lowercase().split_whitespace().map(str::to_string).collect()
}

unsafe fn set_count(h: HWND, n: usize) {
    SendMessageW(h, LVM_SETITEMCOUNT_, n, 0);
    fit_columns(h);
    InvalidateRect(h, null(), 0);
}

fn dir_of(path: &str, name: usize) -> &str {
    path[..name].trim_end_matches(['\\', '/'])
}

unsafe fn clear_selection(h: HWND) {
    let mut it: LVITEMW = std::mem::zeroed();
    it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(h, LVM_SETITEMSTATE_, usize::MAX, &it as *const _ as isize);
}

unsafe fn select_row(h: HWND, i: usize) {
    let mut it: LVITEMW = std::mem::zeroed();
    it.stateMask = LVIS_SELECTED | LVIS_FOCUSED;
    it.state = LVIS_SELECTED | LVIS_FOCUSED;
    SendMessageW(h, LVM_SETITEMSTATE_, i, &it as *const _ as isize);
    SendMessageW(h, LVM_ENSUREVISIBLE, i, 0);
}

fn first_selected(h: HWND) -> Option<usize> {
    let i = unsafe { SendMessageW(h, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize) };
    if i >= 0 {
        Some(i as usize)
    } else {
        None
    }
}

fn all_selected(h: HWND) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = usize::MAX;
    loop {
        let n = unsafe { SendMessageW(h, LVM_GETNEXTITEM, i, LVNI_SELECTED as isize) };
        if n < 0 {
            return out;
        }
        out.push(n as usize);
        i = n as usize;
    }
}

unsafe fn msg(t: &str, flags: u32) -> i32 {
    MessageBoxW(app().hwnd, w(t).as_ptr(), w("Transcript Toolkit").as_ptr(), flags)
}

unsafe fn open_path(p: &str) {
    ShellExecuteW(app().hwnd, w("open").as_ptr(), w(p).as_ptr(), null(), null(), SW_SHOWNORMAL);
}

unsafe fn reveal(p: &Path) {
    let args = format!("/select,\"{}\"", p.display());
    ShellExecuteW(app().hwnd, w("open").as_ptr(), w("explorer.exe").as_ptr(), w(&args).as_ptr(), null(), SW_SHOWNORMAL);
}

unsafe fn copy_text(t: &str) {
    let u: Vec<u16> = t.encode_utf16().collect();
    tv::set_clipboard(app().hwnd, &u);
}

struct Ptr(HWND);
unsafe impl Send for Ptr {}
unsafe impl Sync for Ptr {}
impl Ptr {
    fn post<T>(&self, m: u32, gen: usize, v: T) {
        unsafe {
            PostMessageW(self.0, m, gen, Box::into_raw(Box::new(v)) as isize);
        }
    }
}

unsafe fn pick_folder(title: &str) -> Option<String> {
    let a = app();
    let t = w(title);
    let mut name = [0u16; 260];
    let bi = BROWSEINFOW {
        hwndOwner: a.hwnd,
        pidlRoot: null_mut(),
        pszDisplayName: name.as_mut_ptr(),
        lpszTitle: t.as_ptr(),
        ulFlags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE | BIF_EDITBOX,
        lpfn: None,
        lParam: 0,
        iImage: 0,
    };
    let id = SHBrowseForFolderW(&bi);
    if id.is_null() {
        return None;
    }
    let mut path = [0u16; 1024];
    let ok = SHGetPathFromIDListW(id, path.as_mut_ptr());
    CoTaskMemFree(id as *const _);
    if ok == 0 {
        return None;
    }
    let n = path.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&path[..n]))
}

unsafe fn save_dialog(name: &str, filter: &str, ext: &str, dir: Option<&str>) -> Option<String> {
    let a = app();
    let mut buf = [0u16; 1024];
    let safe: String =
        name.chars().filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') && !c.is_control()).take(120).collect();
    for (i, u) in safe.encode_utf16().enumerate() {
        buf[i] = u;
    }
    let f: Vec<u16> = filter.encode_utf16().chain([0, 0]).map(|c| if c == b'|' as u16 { 0 } else { c }).collect();
    let d = w(ext);
    let init = dir.filter(|d| Path::new(d).is_dir()).map(w);
    let mut o: OPENFILENAMEW = std::mem::zeroed();
    o.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    o.hwndOwner = a.hwnd;
    o.lpstrFilter = f.as_ptr();
    o.lpstrFile = buf.as_mut_ptr();
    o.nMaxFile = buf.len() as u32;
    o.lpstrDefExt = d.as_ptr();
    o.lpstrInitialDir = init.as_ref().map(|v| v.as_ptr()).unwrap_or(null());
    o.Flags = OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;
    if GetSaveFileNameW(&mut o) == 0 {
        return None;
    }
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    Some(String::from_utf16_lossy(&buf[..n]))
}

// ---------------------------------------------------------------- scanning

unsafe fn start_scan() {
    let a = app();
    if a.scanning {
        a.rescan_after = true;
        return;
    }
    a.scanning = true;
    status("Scanning transcripts...");
    let extra = settings::get().roots;
    let hwnd = Ptr(a.hwnd);
    std::thread::spawn(move || {
        let hw = &hwnd;
        let ix = scan::scan(&extra, &|d, t| {
            PostMessageW(hw.0, WM_SCAN_PROGRESS, d, t as isize);
        });
        hw.post(WM_SCAN_DONE, 0, Arc::new(ix));
    });
}

/// Makes every piece of background work started against the index in hand count as out of date, so its
/// result is dropped when it arrives: its chat and file numbers belong to that index.
unsafe fn forget_pending() {
    let a = app();
    a.gen += 1;
    a.chat_gen += 1;
    a.preview_gen += 1;
    a.find_gen += 1;
    a.search_gen.fetch_add(1, Ordering::SeqCst);
    a.hits.clear();
    a.find_blocks.clear();
    a.find_session = None;
    a.find_pending = None;
    a.blocks_for = None;
    a.open_calls.clear();
    set_count(a.find_list, 0);
    tv::set_doc(a.find_view, Doc::default(), false);
}

unsafe fn on_scan_done(ix: Arc<Index>) {
    let a = app();
    a.scanning = false;
    let (s, now) = (settings::get(), now_ms());
    if s.update_check && now - s.last_update_check > update::WEEK_MS && now - a.update_tried > update::RETRY_MS {
        start_update_check(false);
    }
    if IsWindowVisible(a.hwnd) == 0 {
        // Closed to the tray while scanning: don't hold the index in memory, and don't scan again for nobody.
        a.rescan_after = false;
        return;
    }
    forget_pending();
    a.path_ix = ix.entries.iter().enumerate().map(|(i, e)| (e.lower.clone(), i as u32)).collect();
    a.ix = Some(ix.clone());
    fill_intro(&ix);
    a.current_file = None;
    a.current_chat = None;
    a.versions.clear();
    a.blocks.clear();
    a.find_session = None;
    set_count(a.ver_list, 0);
    tv::set_doc(a.file_view, Doc::default(), false);
    tv::set_doc(a.chat_view, Doc::default(), false);
    set_text(a.chat_info, "");
    update_note();
    fill_projects(&ix);
    refresh_rec();
    refresh_files();
    refresh_chats();
    set_status();
    if a.page == PAGE_SET {
        fill_settings();
    }
    // The search's results named chats by their place in the old index: ask again in the new one.
    if a.searched && (!text_of(a.find_q).trim().is_empty() || checked(a.find_prompts)) {
        run_search();
    }
    if a.rescan_after {
        a.rescan_after = false;
        start_scan();
    }
}

unsafe fn set_status() {
    let a = app();
    let Some(ix) = &a.ix else { return };
    let s = settings::get();
    let (logs, files) = scan::skipped();
    let v = match (s.vault, logs + files) {
        (on, 0) => if on { "Vault on" } else { "Vault off" }.to_string(),
        // Never silent about input that could not be read.
        (_, _) => format!("{} could not be read (see the README on reporting it)", plural(logs + files, "log or file", "logs or files")),
    };
    // Each part opens the page it is about. A newer version stays mentioned until the app is updated.
    let mut parts = vec![
        (plural(ix.entries.len(), "file", "files"), PAGE_FILE),
        (plural(ix.sessions.iter().filter(|s| !s.sub).count(), "chat", "chats"), PAGE_CHAT),
        (format!("Scanned in {} s", ttk_core::words::seconds(ix.millis)), 0),
        (v, PAGE_SET),
    ];
    if let Some(r) = &a.update_found {
        parts.push((format!("Version {} is available (Settings)", r.version), PAGE_SET));
    }
    status(&parts.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(STATUS_SEP));
    a.status_parts = parts;
}

/// The intro's account of this PC's transcripts: the rows `ttk` prints, in its colours.
unsafe fn fill_intro(ix: &Index) {
    let a = app();
    let cols = match tv::columns(a.intro_audit) {
        0 => 86,
        n => n.saturating_sub(2),
    };
    let audit = audit::run(&ix.sessions, ttk_core::paths::now_ms());
    a.bar = (audit.talk, audit.bytes);
    InvalidateRect(a.intro_bar, null(), 0);
    let mut d = Doc::default();
    let rows = audit::rows(&audit);
    if rows.is_empty() {
        d.push("No agent transcripts were found. Looked in:", tv::C_AGENT, None);
        for (i, s) in ix.sources.iter().enumerate() {
            d.push(&format!("  {:<12} {}", agents::get(i as u8).product, s.root), tv::C_NORM, None);
        }
        d.push("", tv::C_NORM, None);
        d.push("Add folder... below reads transcripts kept somewhere else, such as a backup.", tv::C_DIM, Some(cols));
    }
    for (label, text) in rows {
        // The app masks secrets only with Hide secrets on, so it says so instead of what `ttk` does.
        let text = if label == "Secrets" {
            format!(
                "{} in {}, in plain text. Hide secrets masks them in what the app shows and exports.",
                plural(audit.secrets as usize, "key-shaped string", "key-shaped strings"),
                plural(audit.secret_chats as usize, "log", "logs")
            )
        } else {
            text
        };
        let color = match label {
            "Found" => tv::C_AGENT,
            "At risk" | "Secrets" => tv::C_USER,
            _ => tv::C_NORM,
        };
        for line in hanging(label, &text, cols) {
            d.push(&line, color, None);
        }
    }
    tv::set_doc(a.intro_audit, d, false);
}

/// A label, then its text wrapped to `cols` with every line after the first indented under the text.
fn hanging(label: &str, text: &str, cols: usize) -> Vec<String> {
    let width = cols.saturating_sub(10).max(30);
    // A short item of a list, such as "VS Code Copilot Chat 1,", stays on one line; longer text wraps by word.
    let items: Vec<&str> = text.split(", ").collect();
    let mut words: Vec<String> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let item = if i + 1 < items.len() { format!("{item},") } else { item.to_string() };
        if item.chars().count() <= 32 {
            words.push(item);
        } else {
            words.extend(item.split(' ').map(str::to_string));
        }
    }
    let mut out = Vec::new();
    let mut line = String::new();
    for word in words {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    out.push(line);
    out.iter().enumerate().map(|(i, l)| if i == 0 { format!("{label:<10}{l}") } else { format!("{:10}{l}", "") }).collect()
}

/// The line under the Recover headline. It warns about Claude Code's 30-day cleanup until the vault is on.
unsafe fn update_note() {
    let a = app();
    let s = settings::get();
    let days = vault::claude_cleanup_days();
    let mut soon = 0;
    if let Some(ix) = &a.ix {
        let cutoff = now_ms() - (days - 7).max(0) * 86_400_000;
        soon = ix.sessions.iter().filter(|x| x.agent == CLAUDE && !x.sub && x.mtime < cutoff && !vault::is_kept(&x.file)).count();
    }
    let warn = !s.vault;
    let mut text = format!("Claude Code deletes transcripts older than {days} days.");
    if soon > 0 {
        text.push_str(&format!(" {} will reach that age within 7 days.", plural(soon, "transcript", "transcripts")));
    }
    set_text(a.rec_note, &text);
    a.warn = warn;
    for h in [a.rec_note, a.rec_keep] {
        ShowWindow(h, if warn && a.page == PAGE_REC { SW_SHOW } else { SW_HIDE });
    }
    layout();
}

// ---------------------------------------------------------------- Recover

// ---------------------------------------------------------------- the grid of days and the bar

const DAY_MS: i64 = 86_400_000;
// Short enough to fit beside the checkbox at the smallest window size.
const DAYS_HINT: &str = "Click a day to list its chats.";

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

// One hue from light to dark, in the 16-colour palette: no chats, some, more.
const C_DAY_NONE: u32 = rgb(255, 255, 255);
const C_DAY_SOME: u32 = rgb(0, 0, 255);
const C_DAY_MORE: u32 = rgb(0, 0, 128);

/// The days since 1970 of a time, in local time.
/// The day number of a moment in local time, with the offset in force at that moment: a chat from before a
/// change to or from daylight saving time is on the day it was on then.
fn local_day(ms: i64) -> i64 {
    (ms + ttk_core::when::offset_minutes(ms) * 60_000).div_euclid(DAY_MS)
}

/// Monday is 0. 1 January 1970 was a Thursday.
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The day a filter names, when it is just a date such as `2026-11-12`.
fn day_of(filter: &str) -> Option<i64> {
    let t = filter.trim();
    let b = t.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = (t[..4].parse::<i64>().ok()?, t[5..7].parse::<i64>().ok()?, t[8..].parse::<i64>().ok()?);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = ttk_core::when::days_from_civil(y, m, d);
    (civil(day * DAY_MS).2 == d).then_some(day)
}

/// Where the grid's cells are: the first day shown, today, how many weeks fit beside the legend, and the
/// size of a cell and of a cell with its gap, in pixels.
struct Grid {
    first: i64,
    today: i64,
    weeks: i64,
    cell: i32,
    step: i32,
}

unsafe fn grid(h: HWND) -> Grid {
    let a = app();
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    let (cell, step) = (a.s(7), a.s(9));
    let weeks = (((rc.right - a.s(LEGEND_W)) / step).max(1) as i64).min(53);
    let today = local_day(ttk_core::paths::now_ms());
    let first = today - weekday(today) - (weeks - 1) * 7;
    Grid { first, today, weeks, cell, step }
}

const LEGEND_W: i32 = 86;

/// The day of the cell at a point, if there is one.
fn day_at(g: &Grid, x: i32, y: i32) -> Option<i64> {
    if x < 0 || y < 0 || x % g.step >= g.cell || y % g.step >= g.cell {
        return None;
    }
    let (c, r) = ((x / g.step) as i64, (y / g.step) as i64);
    let d = g.first + c * 7 + r;
    (c < g.weeks && r < 7 && d <= g.today).then_some(d)
}

unsafe fn fill(dc: HDC, x: i32, y: i32, w: i32, h: i32, color: u32) {
    let b = CreateSolidBrush(color);
    let rc = RECT { left: x, top: y, right: x + w, bottom: y + h };
    FillRect(dc, &rc, b);
    DeleteObject(b as HGDIOBJ);
}

/// Writes text and says how wide it was.
unsafe fn text_out(dc: HDC, x: i32, y: i32, t: &str) -> i32 {
    let u: Vec<u16> = t.encode_utf16().collect();
    TextOutW(dc, x, y, u.as_ptr(), u.len() as i32);
    let mut size = SIZE { cx: 0, cy: 0 };
    GetTextExtentPoint32W(dc, u.as_ptr(), u.len() as i32, &mut size);
    size.cx
}

/// A swatch: a small square of one colour with a dark edge, so white shows on the grey face too.
unsafe fn swatch(dc: HDC, x: i32, y: i32, size: i32, color: u32) {
    fill(dc, x, y, size, size, rgb(128, 128, 128));
    fill(dc, x + 1, y + 1, size - 2, size - 2, color);
}

unsafe fn paint_days(h: HWND) {
    let a = app();
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    FillRect(dc, &rc, a.face);
    let g = grid(h);
    let k = a.day_k.max(1);
    for c in 0..g.weeks {
        for r in 0..7 {
            let d = g.first + c * 7 + r;
            if d > g.today {
                continue;
            }
            let n = a.day_counts.get(&d).copied().unwrap_or(0);
            let color = match n {
                0 => C_DAY_NONE,
                n if n <= k => C_DAY_SOME,
                _ => C_DAY_MORE,
            };
            let (x, y) = (c as i32 * g.step, r as i32 * g.step);
            fill(dc, x, y, g.cell, g.cell, color);
            // The day the filter names wears a red frame, which no shade of the scale uses.
            if a.day_chosen == Some(d) {
                let red = CreateSolidBrush(rgb(255, 0, 0));
                let around = RECT { left: x - 1, top: y - 1, right: x + g.cell + 1, bottom: y + g.cell + 1 };
                FrameRect(dc, &around, red);
                DeleteObject(red as HGDIOBJ);
            }
        }
    }
    // The legend: what each shade means.
    let old = SelectObject(dc, a.font as HGDIOBJ);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rgb(0, 0, 0));
    let lx = g.weeks as i32 * g.step + a.s(8);
    let some = if k == 1 { "1".to_string() } else { format!("1 to {k}") };
    for (i, (color, label)) in
        [(C_DAY_NONE, "none".to_string()), (C_DAY_SOME, some), (C_DAY_MORE, format!("{} or more", k + 1))].iter().enumerate()
    {
        let y = i as i32 * a.s(20) + a.s(2);
        swatch(dc, lx, y + a.s(3), a.s(9), *color);
        text_out(dc, lx + a.s(14), y, label);
    }
    SelectObject(dc, old);
    EndPaint(h, &ps);
}

/// The days grid: drawn here, and it answers the mouse itself.
unsafe extern "system" fn days_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let a = app();
    match m {
        WM_PAINT => {
            paint_days(h);
            0
        }
        WM_ERASEBKGND => 1,
        WM_MOUSEMOVE => {
            let day = day_at(&grid(h), lo(lp), hi(lp));
            if day != a.day_hover {
                a.day_hover = day;
                let text = match day {
                    Some(d) => {
                        let (y, mo, dd, _, _) = civil(d * DAY_MS);
                        let n = a.day_counts.get(&d).copied().unwrap_or(0);
                        let name = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][weekday(d) as usize];
                        format!("{name} {y:04}-{mo:02}-{dd:02}: {}", plural(n as usize, "chat", "chats"))
                    }
                    None => DAYS_HINT.to_string(),
                };
                set_text(a.chat_days_info, &text);
            }
            let mut t =
                TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
            0
        }
        WM_MOUSELEAVE => {
            a.day_hover = None;
            set_text(a.chat_days_info, DAYS_HINT);
            0
        }
        WM_SETCURSOR => {
            // Where the pointer is now: the last hover can be stale after the grid scrolled or was refilled.
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            ScreenToClient(h, &mut pt);
            let busy = day_at(&grid(h), pt.x, pt.y).is_some_and(|d| a.day_counts.contains_key(&d));
            SetCursor(LoadCursorW(null_mut(), if busy { IDC_HAND } else { IDC_ARROW }));
            1
        }
        // A day with chats lists them; the same day again lists every day.
        WM_LBUTTONUP => {
            if let Some(d) = day_at(&grid(h), lo(lp), hi(lp)).filter(|d| a.day_counts.contains_key(d)) {
                let text = if a.day_chosen == Some(d) {
                    String::new()
                } else {
                    let (y, mo, dd, _, _) = civil(d * DAY_MS);
                    format!("{y:04}-{mo:02}-{dd:02}")
                };
                set_text(a.chat_filter, &text);
            }
            0
        }
        _ => static_default(h, m, wp, lp),
    }
}

unsafe fn paint_bar(h: HWND) {
    let a = app();
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    FillRect(dc, &rc, a.face);
    let (talk, all) = a.bar;
    // A Win9x progress bar: a sunken white field, filled in navy for the conversation's share.
    let mut field = RECT { left: 0, top: 0, right: a.s(300), bottom: rc.bottom };
    if let Some(share) = (u64::from((field.right - field.left).unsigned_abs()) * talk.min(all)).checked_div(all) {
        DrawEdge(dc, &mut field, EDGE_SUNKEN, BF_RECT | BF_ADJUST);
        FillRect(dc, &field, GetStockObject(WHITE_BRUSH) as HBRUSH);
        let part = (share as i32).min(field.right - field.left);
        fill(dc, field.left, field.top, if talk > 0 { part.max(1) } else { 0 }, field.bottom - field.top, C_DAY_MORE);
        let old = SelectObject(dc, a.font as HGDIOBJ);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, rgb(0, 0, 0));
        let y = (rc.bottom - a.s(13)) / 2;
        let mut x = a.s(312);
        swatch(dc, x, y + a.s(2), a.s(9), C_DAY_MORE);
        x += a.s(14) + text_out(dc, x + a.s(14), y, &format!("conversation, {}", ttk_core::words::bytes(talk)));
        x += a.s(16);
        swatch(dc, x, y + a.s(2), a.s(9), C_DAY_NONE);
        text_out(dc, x + a.s(14), y, &format!("tool output and bookkeeping, {}", ttk_core::words::bytes(all.saturating_sub(talk))));
        SelectObject(dc, old);
    }
    EndPaint(h, &ps);
}

unsafe extern "system" fn bar_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_PAINT => {
            paint_bar(h);
            0
        }
        WM_ERASEBKGND => 1,
        _ => static_default(h, m, wp, lp),
    }
}

/// The window procedure of the system's static controls, which the drawn ones hand everything else to.
static STATIC_PROC: AtomicIsize = AtomicIsize::new(0);

unsafe fn subclass(h: HWND, proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT) {
    let old = SetWindowLongPtrW(h, GWLP_WNDPROC, proc as *const () as isize);
    STATIC_PROC.store(old, Ordering::Relaxed);
}

unsafe fn static_default(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the value was returned by SetWindowLongPtrW(GWLP_WNDPROC) for a static control.
    let proc: WNDPROC = std::mem::transmute::<isize, WNDPROC>(STATIC_PROC.load(Ordering::Relaxed));
    CallWindowProcW(proc, h, m, wp, lp)
}

/// Fills the project box: every project with files that are not temporary, most recently active first, and
/// finds the chosen one again by its folder.
unsafe fn fill_projects(ix: &Index) {
    let a = app();
    let mut last: HashMap<u32, i64> = HashMap::new();
    for e in ix.entries.iter().filter(|e| !e.noise) {
        let l = last.entry(e.proj).or_default();
        *l = (*l).max(e.last);
    }
    let mut ids: Vec<u32> = last.keys().copied().collect();
    ttk_core::sort::by_key(&mut ids, |p| std::cmp::Reverse(last[p]));
    a.proj_sel = a.proj_root.as_ref().and_then(|r| ix.projects.iter().position(|p| p.root.eq_ignore_ascii_case(r))).map(|i| i as u32);
    if a.proj_sel.is_some_and(|p| !last.contains_key(&p)) {
        ids.insert(0, a.proj_sel.unwrap_or_default());
    }
    SendMessageW(a.proj_box, CB_RESETCONTENT_, 0, 0);
    a.proj_items = std::iter::once(None).chain(ids.into_iter().map(Some)).collect();
    for item in &a.proj_items {
        let text = match item {
            None => "All projects".to_string(),
            Some(p) => ix.projects[*p as usize].name.clone(),
        };
        SendMessageW(a.proj_box, CB_ADDSTRING_, 0, w(&text).as_ptr() as isize);
    }
    let at = a.proj_items.iter().position(|i| *i == a.proj_sel).unwrap_or(0);
    SendMessageW(a.proj_box, CB_SETCURSEL_, at, 0);
}

/// Limits every tab to `p`, or lifts the limit, and shows the choice in the project box.
unsafe fn choose_project(p: Option<u32>) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    a.proj_sel = p;
    a.proj_root = p.map(|p| ix.projects[p as usize].root.clone());
    if let Some(at) = a.proj_items.iter().position(|i| *i == p) {
        SendMessageW(a.proj_box, CB_SETCURSEL_, at, 0);
    }
    refresh_rec();
    refresh_files();
    refresh_chats();
    if a.searched && (!text_of(a.find_q).trim().is_empty() || checked(a.find_prompts)) {
        run_search();
    }
    if let Some(p) = p {
        status(&ix.projects[p as usize].root);
    } else {
        set_status();
    }
}

/// Which chats belong to the chosen project, by index, or None when every project is shown.
fn chats_in(ix: &Index, proj: Option<u32>) -> Option<Vec<bool>> {
    let p = &ix.projects[proj? as usize];
    let scope = ttk_core::project::at(Path::new(&p.root));
    Some(ix.sessions.iter().map(|s| scope.holds(s)).collect())
}

/// `chats_in` for the chosen project, worked out once per project choice and index.
unsafe fn held_now(ix: &Arc<Index>) -> Option<Arc<Vec<bool>>> {
    let a = app();
    let proj = a.proj_sel?;
    if let Some((of, p, v)) = &a.held {
        if *p == proj && std::sync::Weak::ptr_eq(of, &Arc::downgrade(ix)) && v.len() == ix.sessions.len() {
            return Some(v.clone());
        }
    }
    let v = Arc::new(chats_in(ix, Some(proj))?);
    a.held = Some((Arc::downgrade(ix), proj, v.clone()));
    Some(v)
}

fn rec_wanted(e: &scan::Entry, noise: bool) -> bool {
    e.disk == Disk::Missing && e.q != Q::None && (!e.noise || noise)
}

unsafe fn refresh_rec() {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let t = terms(&text_of(a.rec_filter));
    let noise = checked(a.rec_noise);
    // Two counts: files that vanished from a folder that is still there, and files whose folder went too.
    let (mut here, mut whole, mut swept) = (0usize, 0usize, 0usize);
    let mut per: HashMap<u32, ProjRow> = HashMap::new();
    let mut all = ProjRow { id: None, files: 0, whole: 0, last: 0, here: 0 };
    for e in ix.entries.iter().filter(|e| rec_wanted(e, noise)) {
        if e.folder_gone {
            swept += 1;
        } else {
            here += 1;
            whole += usize::from(e.q != Q::Partial);
        }
        if !matches(&e.lower, &t) {
            continue;
        }
        let r = per.entry(e.proj).or_insert(ProjRow { id: Some(e.proj), files: 0, whole: 0, last: 0, here: 0 });
        for r in [r, &mut all] {
            r.files += 1;
            r.whole += usize::from(e.q != Q::Partial);
            r.last = r.last.max(e.last);
            r.here += usize::from(!e.folder_gone);
        }
    }
    let mut rows: Vec<ProjRow> = per.into_values().collect();
    // Projects that are still on disk come first; the ones that are gone altogether follow.
    ttk_core::sort::by_key(&mut rows, |r| (r.here == 0, std::cmp::Reverse(r.last)));
    rows.insert(0, all);
    a.projs = rows;
    // The chosen project may have nothing missing; then no row is selected and the list is empty.
    clear_selection(a.rec_proj);
    set_count(a.rec_proj, a.projs.len());
    if let Some(sel) = a.projs.iter().position(|r| r.id == a.proj_sel) {
        a.sel_pending[4] = true;
        select_row(a.rec_proj, sel);
        a.sel_pending[4] = false;
    }
    fill_rec();

    let mut msg = match here {
        0 => "No files are missing from a folder that still exists.".to_string(),
        _ => format!(
            "{} missing from folders that still exist. {} can be restored in full, {} in part.",
            plural(here, "file", "files"),
            commas(whole),
            commas(here - whole)
        ),
    };
    if swept > 0 {
        msg.push_str(&format!(" {} more went with folders that are gone.", commas(swept)));
    }
    set_text(a.rec_headline, &msg);
    let mut item: TCITEMW = std::mem::zeroed();
    let mut label = w(&format!("Recover ({})", commas(here)));
    item.mask = TCIF_TEXT;
    item.pszText = label.as_mut_ptr();
    SendMessageW(a.tab, TCM_SETITEM, PAGE_REC - 1, &item as *const _ as isize);
}

/// Fills the file list for the selected project.
unsafe fn fill_rec() {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let t = terms(&text_of(a.rec_filter));
    let noise = checked(a.rec_noise);
    let proj = a.proj_sel;
    let mut out: Vec<u32> = ix
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| rec_wanted(e, noise) && proj.is_none_or(|p| e.proj == p) && matches(&e.lower, &t))
        .map(|(i, _)| i as u32)
        .collect();
    let s = a.rec_sort;
    ttk_core::sort::by(&mut out, |&x, &y| {
        let (p, q) = (&ix.entries[x as usize], &ix.entries[y as usize]);
        let o = match s.col {
            0 => p.lower[p.name..].cmp(&q.lower[q.name..]),
            1 => rel_dir(&ix, p, proj.is_none())
                .to_lowercase()
                .cmp(&rel_dir(&ix, q, proj.is_none()).to_lowercase())
                .then(p.lower[p.name..].cmp(&q.lower[q.name..])),
            2 => p.agent.cmp(&q.agent),
            3 => p.last.cmp(&q.last),
            4 => p.q.cmp(&q.q),
            5 => (p.deleted, p.folder_gone).cmp(&(q.deleted, q.folder_gone)),
            // The order the page opens in: files worth looking at first. Still-existing folders before
            // vanished ones, then the files with the most history, then the most recent.
            _ => (p.folder_gone, p.deleted, std::cmp::Reverse(p.evs.len()), std::cmp::Reverse(p.last)).cmp(&(
                q.folder_gone,
                q.deleted,
                std::cmp::Reverse(q.evs.len()),
                std::cmp::Reverse(q.last),
            )),
        };
        if s.desc {
            o.reverse()
        } else {
            o
        }
    });
    a.rec = out;
    clear_selection(a.rec_list);
    set_count(a.rec_list, a.rec.len());
    on_rec_selection();
}

/// The folder of a file inside its project, like `src\ui`. With `named`, it starts with the project name.
fn rel_dir(ix: &Index, e: &scan::Entry, named: bool) -> String {
    let p = &ix.projects[e.proj as usize];
    let dir = dir_of(&e.path, e.name);
    let rel = dir.get(p.root.len()..).unwrap_or("").trim_start_matches(['\\', '/']);
    match (named, rel.is_empty()) {
        (true, true) => p.name.clone(),
        (true, false) => format!("{}\\{rel}", p.name),
        (false, true) => ".".to_string(),
        (false, false) => rel.to_string(),
    }
}

unsafe fn on_rec_selection() {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let rows = all_selected(a.rec_list);
    let n = rows.len();
    set_text(
        a.rec_selected,
        &if n == 0 { plural(a.rec.len(), "file", "files") } else { format!("{} of {} selected", commas(n), commas(a.rec.len())) },
    );
    EnableWindow(a.rec_restore, i32::from(n > 0));
    EnableWindow(a.rec_putback, i32::from(n > 0));
    EnableWindow(a.rec_open, i32::from(n == 1));
    a.preview_gen += 1;
    match n {
        0 => {
            set_text(a.rec_info, "Preview");
            let mut d = Doc::default();
            d.push("Select a file to preview the version that will be restored.", tv::C_DIM, None);
            tv::set_doc(a.rec_preview, d, false);
        }
        1 => {
            let Some(&e) = a.rec.get(rows[0]) else { return };
            let entry = &ix.entries[e as usize];
            set_text(a.rec_info, &format!("{}  ...", entry.path));
            status(&entry.path);
            let gen = a.preview_gen as usize;
            let hwnd = Ptr(a.hwnd);
            std::thread::spawn(move || {
                let v = replay::replay(&ix, &ix.entries[e as usize]);
                hwnd.post(WM_PREVIEW_DONE, gen, (e, v));
            });
        }
        _ => {
            let mut q = [0usize; 3];
            for r in &rows {
                if let Some(&e) = a.rec.get(*r) {
                    let k = ix.entries[e as usize].q as usize;
                    if k < 3 {
                        q[k] += 1;
                    }
                }
            }
            set_text(
                a.rec_info,
                &format!("{} selected: {} exact, {} reconstructed, {} partial", commas(n), commas(q[0]), commas(q[1]), commas(q[2])),
            );
            let mut d = Doc::default();
            d.push("Select a single file to preview it.", tv::C_DIM, None);
            tv::set_doc(a.rec_preview, d, false);
        }
    }
}

unsafe fn on_preview(e: u32, v: Vec<Version>) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let entry = &ix.entries[e as usize];
    let mut d = Doc::default();
    match v.iter().rev().find(|x| x.text.is_some()) {
        Some(last) => {
            let s = &ix.sessions[last.session as usize];
            let text = last.text.as_ref().unwrap();
            let lines = text.lines().count();
            set_text(
                a.rec_info,
                &format!(
                    "{}  |  {}  |  {}  |  {}  |  {}: {}",
                    &entry.path[entry.name..],
                    last.q.name(),
                    plural(lines, "line", "lines"),
                    when(last.ts),
                    agents::get(s.agent).name,
                    s.title
                ),
            );
            d.gutter = true;
            d.push(text, tv::C_NORM, None);
        }
        None => {
            set_text(a.rec_info, &entry.path);
            d.push("(no content in log)", tv::C_DIM, None);
        }
    }
    tv::set_doc(a.rec_preview, d, false);
}

unsafe fn do_restore(in_place: bool) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    if a.busy_restore {
        return;
    }
    let rows = all_selected(a.rec_list);
    if rows.is_empty() {
        msg("Select one or more files first.", MB_ICONINFORMATION);
        return;
    }
    let picks: Vec<u32> = rows.iter().filter_map(|&r| a.rec.get(r).copied()).collect();
    let root = if in_place {
        let first = &ix.entries[picks[0] as usize].path;
        let more =
            if picks.len() > 1 { format!("\nand {} more", plural(picks.len() - 1, "other file", "other files")) } else { String::new() };
        let ask = format!(
            "Restore {} to the original location?\n\n{first}{more}\n\nExisting files are not overwritten. Partial files are saved with a .partial extension.",
            plural(picks.len(), "file", "files")
        );
        if msg(&ask, MB_OKCANCEL | MB_ICONQUESTION) != IDOK {
            return;
        }
        None
    } else {
        let Some(dir) = pick_folder("Select a folder. Files are restored with their original folder structure.") else { return };
        Some(dir)
    };
    a.busy_restore = true;
    status(&format!("Restoring {}...", plural(picks.len(), "file", "files")));
    let hwnd = Ptr(a.hwnd);
    std::thread::spawn(move || {
        let r = run_restore(&ix, &picks, root.as_deref().map(Path::new));
        hwnd.post(WM_RESTORE_DONE, usize::from(root.is_none()), r);
    });
}

/// Writes files out. With no root they go back to their original paths. Returns the report and a path to show.
fn run_restore(ix: &Index, picks: &[u32], root: Option<&Path>) -> (String, Option<PathBuf>) {
    let (mut ok, mut failed, mut exists) = ([0usize; 3], 0usize, 0usize);
    let mut first = None;
    for &p in picks {
        let e = &ix.entries[p as usize];
        let v = replay::replay(ix, e);
        let Some((text, q)) = replay::latest(&v) else {
            failed += 1;
            continue;
        };
        let dest = match root {
            Some(r) => replay::target_for(r, &e.path),
            None => Some(PathBuf::from(&e.path)),
        };
        let Some(mut dest) = dest else {
            failed += 1;
            continue;
        };
        if q == Q::Partial {
            let mut n = dest.file_name().unwrap_or_default().to_os_string();
            n.push(".partial");
            dest = dest.with_file_name(n);
        }
        if root.is_none() && dest.exists() {
            exists += 1;
            continue;
        }
        let made = dest.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok());
        match replay::write_new(dest, text.as_bytes()).ok().filter(|_| made) {
            Some(dest) => {
                ok[q as usize] += 1;
                first.get_or_insert(dest);
            }
            None => failed += 1,
        }
    }
    let count: usize = ok.iter().sum();
    let mut s = format!(
        "Restored {}.\n\n  exact: {}\n  reconstructed: {}\n  partial: {}",
        plural(count, "file", "files"),
        commas(ok[0]),
        commas(ok[1]),
        commas(ok[2])
    );
    if exists > 0 {
        s.push_str(&format!("\n  skipped: {} (file already exists)", commas(exists)));
    }
    if failed > 0 {
        s.push_str(&format!("\n  failed: {}", commas(failed)));
    }
    if first.is_some() {
        s.push_str("\n\nOpen the folder?");
    }
    (s, first)
}

// ---------------------------------------------------------------- Files

unsafe fn refresh_files() {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let t = terms(&text_of(a.file_filter));
    let only = checked(a.file_missing);
    let proj = a.proj_sel;
    let mut out: Vec<u32> = ix
        .entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.q != Q::None && proj.is_none_or(|p| e.proj == p) && (!only || e.disk == Disk::Missing) && matches(&e.lower, &t))
        .map(|(i, _)| i as u32)
        .collect();
    let s = a.file_sort;
    ttk_core::sort::by(&mut out, |&x, &y| {
        let (p, q) = (&ix.entries[x as usize], &ix.entries[y as usize]);
        let o = match s.col {
            0 => p.last.cmp(&q.last),
            1 => p.evs.len().cmp(&q.evs.len()),
            _ => (p.disk == Disk::Present).cmp(&(q.disk == Disk::Present)),
        };
        if s.desc {
            o.reverse()
        } else {
            o
        }
    });
    a.files = out;
    clear_selection(a.file_list);
    set_count(a.file_list, a.files.len());
}

unsafe fn open_file_entry(entry: u32) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    a.current_file = Some(entry);
    let e = &ix.entries[entry as usize];
    let disk = match e.disk {
        Disk::Present => "on disk",
        Disk::Missing => "missing",
        Disk::Unknown => "drive unavailable",
    };
    set_text(a.file_path, &format!("{}   ({disk})", e.path));
    a.gen += 1;
    let gen = a.gen as usize;
    let hwnd = Ptr(a.hwnd);
    std::thread::spawn(move || {
        let v = replay::replay(&ix, &ix.entries[entry as usize]);
        hwnd.post(WM_REPLAY_DONE, gen, v);
    });
}

fn diff_doc(doc: &mut Doc, a: &str, b: &str) {
    let d = replay::diff(a, b);
    if d.is_empty() {
        doc.push("(no differences)", tv::C_DIM, None);
    }
    for (k, l) in d {
        let c = match k {
            '+' => tv::C_ADD,
            '-' => tv::C_DEL,
            '@' => tv::C_HUNK,
            _ => tv::C_NORM,
        };
        if k == '@' {
            doc.push(&l, c, None);
        } else {
            doc.push(&format!("{k} {l}"), c, None);
        }
    }
}

unsafe fn show_version() {
    let a = app();
    let Some(row) = first_selected(a.ver_list) else { return };
    let n = a.versions.len();
    if row >= n {
        return;
    }
    let idx = n - 1 - row;
    let mut doc = Doc::default();
    let mode = SendMessageW(a.file_mode, CB_GETCURSEL_, 0, 0);
    match (&a.versions[idx].text, mode) {
        (None, _) => doc.push("(deleted)", tv::C_DIM, None),
        (Some(t), 1) => match a.versions[..idx].iter().rev().find_map(|v| v.text.clone()) {
            None => doc.push("(first version)", tv::C_DIM, None),
            Some(p) => diff_doc(&mut doc, &p, t),
        },
        (Some(t), 2) => {
            let path = a.current_file.and_then(|c| a.ix.as_ref().map(|ix| ix.entries[c as usize].path.clone())).unwrap_or_default();
            match std::fs::read(&path) {
                Ok(b) => {
                    doc.push("- selected version   + file on disk", tv::C_DIM, None);
                    diff_doc(&mut doc, t, &String::from_utf8_lossy(&b));
                }
                Err(_) => doc.push("(file not on disk)", tv::C_DIM, None),
            }
        }
        (Some(t), _) => {
            doc.gutter = true;
            doc.push(t, tv::C_NORM, None);
        }
    }
    tv::set_doc(a.file_view, doc, false);
}

unsafe fn save_version() {
    let a = app();
    let (Some(row), Some(ix), Some(cur)) = (first_selected(a.ver_list), a.ix.clone(), a.current_file) else {
        msg("Select a version first.", MB_ICONINFORMATION);
        return;
    };
    let n = a.versions.len();
    let Some(text) = a.versions.get(n.wrapping_sub(1 + row)).and_then(|v| v.text.clone()) else {
        msg("This version is a deletion and has no content.", MB_ICONINFORMATION);
        return;
    };
    let e = &ix.entries[cur as usize];
    if let Some(p) = save_dialog(&e.path[e.name..], "All files|*.*|", "", Some(dir_of(&e.path, e.name))) {
        if std::fs::write(&p, text.as_bytes()).is_err() {
            msg("Could not write the file.", MB_ICONERROR);
        } else {
            status(&format!("Saved {p}"));
        }
    }
}

unsafe fn jump_to_files(entry: u32) {
    let a = app();
    show_page(PAGE_FILE);
    set_text(a.file_filter, "");
    set_check(a.file_missing, false);
    refresh_files();
    if let Some(p) = a.files.iter().position(|&x| x == entry) {
        select_row(a.file_list, p);
    }
}

// ---------------------------------------------------------------- Chats

unsafe fn refresh_chats() {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let t = terms(&text_of(a.chat_filter));
    let subs = checked(a.chat_sub);
    let held = held_now(&ix);
    let in_scope = |i: usize, s: &scan::Session| (subs || !s.sub) && held.as_ref().is_none_or(|h| h[i]);
    // The grid counts every chat in scope, whatever the filter says, so it still shows the other days.
    a.day_counts.clear();
    for (_, s) in ix.sessions.iter().enumerate().filter(|(i, s)| in_scope(*i, s)) {
        *a.day_counts.entry(local_day(s.when())).or_default() += 1;
    }
    let mut busy: Vec<u32> = a.day_counts.values().copied().collect();
    ttk_core::sort::by_key(&mut busy, |n| *n);
    a.day_k = busy.get(busy.len() / 2).copied().unwrap_or(1).max(1);
    a.day_chosen = day_of(&text_of(a.chat_filter));
    InvalidateRect(a.chat_days, null(), 0);
    let mut out: Vec<u32> = ix
        .sessions
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            let kept = if vault::is_kept(&s.file) { " kept" } else { "" };
            let (y, m, d, _, _) = ttk_core::when::civil(s.when());
            in_scope(*i, s)
                && matches(
                    &format!("{} {} {} {}{kept} {y:04}-{m:02}-{d:02}", s.title, s.project, s.cwd, agents::get(s.agent).name).to_lowercase(),
                    &t,
                )
        })
        .map(|(i, _)| i as u32)
        .collect();
    let s = a.chat_sort;
    ttk_core::sort::by(&mut out, |&x, &y| {
        let (p, q) = (&ix.sessions[x as usize], &ix.sessions[y as usize]);
        let o = match s.col {
            0 => p.title.to_lowercase().cmp(&q.title.to_lowercase()),
            1 => p.project.to_lowercase().cmp(&q.project.to_lowercase()),
            2 => p.agent.cmp(&q.agent),
            // When it was last active: a copied log keeps its chat's dates, not the time it was copied.
            _ => p.when().cmp(&q.when()),
        };
        if s.desc {
            o.reverse()
        } else {
            o
        }
    });
    a.chats = out;
    clear_selection(a.chat_list);
    set_count(a.chat_list, a.chats.len());
}

unsafe fn open_chat(si: u32) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    a.current_chat = Some(si);
    a.chat_files_open = false;
    a.open_calls.clear();
    a.chat_gen += 1;
    let gen = a.chat_gen as usize;
    let hwnd = Ptr(a.hwnd);
    let mut d = Doc::default();
    d.push("Loading...", tv::C_DIM, None);
    tv::set_doc(a.chat_view, d, false);
    let s = &ix.sessions[si as usize];
    EnableWindow(a.chat_resume, i32::from((agents::get(s.agent).resume)(s).is_some() && !s.sub));
    EnableWindow(a.chat_continue, i32::from(!s.sub));
    std::thread::spawn(move || {
        let b = chat::load(&ix.sessions[si as usize]);
        hwnd.post(WM_CHAT_DONE, gen, b);
    });
}

/// Renders a chat into a document. Each line is tagged with its block index, or a file it names in the header.
#[allow(clippy::too_many_arguments)]
unsafe fn chat_doc(
    ix: &Index,
    si: u32,
    blocks: &[Block],
    details: bool,
    think: bool,
    redact: bool,
    cols: usize,
    anchors: &mut Vec<usize>,
) -> Doc {
    let a = app();
    let s = &ix.sessions[si as usize];
    let red = |t: &str| if redact { a.redact(t) } else { t.to_string() };
    let wrap = Some(cols);
    let mut doc = Doc::default();
    doc.tag = TAG_NONE;
    doc.push(&red(&s.title), tv::C_USER, wrap);
    let place = if s.cwd.is_empty() { s.project.clone() } else { s.cwd.clone() };
    doc.push(&red(&format!("{} \u{b7} {place}", agents::get(s.agent).name)), tv::C_DIM, wrap);
    let kept = vault::is_kept(&s.file);
    doc.push(&red(&format!("Log: {}{}", s.file, if kept { "  (vault copy, original deleted)" } else { "" })), tv::C_DIM, wrap);
    let compactions = blocks.iter().filter(|b| b.kind == B::Compact).count();
    doc.push(
        &format!(
            "Last active {} \u{b7} {} \u{b7} {}",
            when(s.when()),
            prompt_count(blocks),
            plural(compactions, "compaction", "compactions")
        ),
        tv::C_DIM,
        None,
    );
    // The files this chat changed, most-changed first. Scratch files and all but the first few are folded
    // away until asked for, so the conversation starts on the first screen.
    let mut seen: Vec<(u32, usize)> = Vec::new();
    for ev in &s.evs {
        if let Some(&e) = a.path_ix.get(&ev.path.to_lowercase()) {
            match seen.iter_mut().find(|x| x.0 == e) {
                Some(x) => x.1 += 1,
                None => seen.push((e, 1)),
            }
        }
    }
    ttk_core::sort::by_key(&mut seen, |&(e, n)| (ix.entries[e as usize].noise, std::cmp::Reverse(n)));
    if !seen.is_empty() {
        let open = a.chat_files_open;
        let few = seen.iter().filter(|x| !ix.entries[x.0 as usize].noise).count().min(4);
        let shown = if open { seen.len().min(400) } else { few };
        doc.push(&format!("Files ({}):", seen.len()), tv::C_DIM, None);
        // Inside the chat's own folder a path is shown from that folder down. Compared on the path itself,
        // ignoring ASCII case, so a cut can never fall inside a character.
        let root = s.cwd.as_str();
        for &(e, n) in seen.iter().take(shown) {
            let en = &ix.entries[e as usize];
            let rel = en
                .path
                .get(..root.len())
                .filter(|head| !root.is_empty() && head.eq_ignore_ascii_case(root))
                .and_then(|_| en.path.get(root.len()..))
                .and_then(|rest| rest.strip_prefix(['\\', '/']));
            let path = rel.unwrap_or(&en.path);
            doc.tag = TAG_FILE | e;
            let mark = if en.disk == Disk::Missing { "missing  " } else { "         " };
            let times = if n > 1 { format!("  x{n}") } else { String::new() };
            doc.push(&format!("  {mark}{}{times}", red(path)), if en.disk == Disk::Missing { tv::C_DEL } else { tv::C_TOOL }, None);
        }
        if seen.len() > few {
            doc.tag = TAG_MORE;
            let line = if open {
                "  Double-click here to show fewer.".to_string()
            } else {
                format!("  ...and {} more. Double-click here to show all.", seen.len() - shown)
            };
            doc.push(&line, tv::C_DIM, None);
        }
        doc.tag = TAG_NONE;
    }
    let mut last = None;
    // A call the user opened on its own shows its input and output right under it. Calls made together have
    // all their output logged after the last of them, so each piece is moved up to the call it answers.
    let of = chat::calls_of(blocks);
    let opened = |bi: usize| !details && blocks[bi].kind == B::Detail && of[bi] != chat::NO_CALL && a.open_calls.contains(&of[bi]);
    let mut under: HashMap<u32, Vec<usize>> = HashMap::new();
    for bi in (0..blocks.len()).filter(|&bi| opened(bi)) {
        under.entry(of[bi]).or_default().push(bi);
    }
    let mut order: Vec<usize> = Vec::with_capacity(blocks.len());
    for bi in (0..blocks.len()).filter(|&bi| !opened(bi)) {
        order.push(bi);
        if let Some(v) = under.get(&(bi as u32)) {
            order.extend(v);
        }
    }
    for bi in order {
        let b = &blocks[bi];
        if !chat::visible(b, details || opened(bi), think) {
            continue;
        }
        // Spacers and headers stay untagged, so jumping to a block lands on its text.
        doc.tag = TAG_NONE;
        let text = red(&b.text);
        let tag = bi as u32;
        match b.kind {
            B::User => {
                doc.push("", tv::C_NORM, None);
                anchors.push(doc.len());
                // A prompt the user went back on is shown, greyed, with a note: the agent never continued from it.
                let (label, color) = if b.flags & SUPERSEDED != 0 {
                    ("You (rewound: retyped below, so the agent did not continue from this)", tv::C_DIM)
                } else if b.flags & QUEUED != 0 {
                    ("You (typed while the agent was working)", tv::C_USER)
                } else {
                    ("You", tv::C_USER)
                };
                let rule = "\u{2500}".repeat(27usize.saturating_sub(label.len()).max(3));
                doc.push(&format!("\u{2500}\u{2500} {label} {rule}"), color, None);
                doc.tag = tag;
                push_text(&mut doc, &text, color, wrap);
                shortened_note(&mut doc, s.agent, b.flags);
            }
            B::Agent => {
                let color = if b.flags & SUPERSEDED != 0 { tv::C_DIM } else { tv::C_AGENT };
                if last != Some(B::Agent) {
                    doc.push("", tv::C_NORM, None);
                    doc.push("\u{2500}\u{2500} Agent \u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}\u{2500}", color, None);
                }
                doc.tag = tag;
                push_text(&mut doc, &text, color, wrap);
                shortened_note(&mut doc, s.agent, b.flags);
            }
            B::Think => {
                doc.tag = tag;
                doc.push(&format!("(thinking) {text}"), tv::C_THINK, wrap)
            }
            B::Tool => {
                doc.tag = tag;
                let color = if b.flags & SUPERSEDED != 0 { tv::C_DIM } else { tv::C_TOOL };
                doc.push(&format!("> {}", chat::tool_line(&text, &s.cwd)), color, wrap)
            }
            B::Detail => {
                doc.tag = tag;
                doc.push(&text, tv::C_DIM, wrap)
            }
            B::Compact => {
                doc.push("", tv::C_NORM, None);
                doc.tag = tag;
                doc.push(&format!("\u{2550}\u{2550} {text}"), tv::C_COMPACT, wrap);
                doc.tag = TAG_NONE;
                doc.push("", tv::C_NORM, None);
            }
            B::Summary => {
                doc.push("Compaction summary:", tv::C_COMPACT, None);
                doc.tag = tag;
                doc.push(&text, tv::C_THINK, wrap);
            }
            B::Recap => {
                doc.push("Recap:", tv::C_COMPACT, None);
                doc.tag = tag;
                doc.push(&text, tv::C_THINK, wrap);
            }
            B::Note => {
                doc.tag = tag;
                doc.push(&format!("- {text}"), tv::C_DIM, wrap)
            }
        }
        last = Some(b.kind);
    }
    if blocks.is_empty() {
        doc.tag = TAG_NONE;
        doc.push("", tv::C_NORM, None);
        doc.push("(no messages)", tv::C_DIM, None);
    }
    doc
}

/// A prompt or reply, with the lines inside code fences in the code colour. A rewound one stays grey.
fn push_text(doc: &mut Doc, text: &str, color: u8, wrap: Option<usize>) {
    if color == tv::C_DIM || !(text.contains("```") || text.contains("~~~")) {
        doc.push(text, color, wrap);
        return;
    }
    let mut inside = false;
    for line in text.split('\n') {
        let fence = line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~");
        doc.push(line, if inside || fence { tv::C_CODE } else { color }, wrap);
        if fence {
            inside = !inside;
        }
    }
}

/// A line under a message that the agent's own log cut short, so it is not mistaken for the whole of it.
fn shortened_note(doc: &mut Doc, agent: u8, flags: u8) {
    if flags & SHORTENED != 0 {
        doc.push(&format!("...(cut short in {}'s own log)", agents::get(agent).product), tv::C_DIM, None);
    }
}

unsafe fn render_chat(keep: bool) {
    let a = app();
    let (Some(ix), Some(si)) = (a.ix.clone(), a.current_chat) else { return };
    if a.blocks_for != Some(si) {
        // Still loading: the blocks at hand are another chat's.
        return;
    }
    let cols = tv::columns(a.chat_view).saturating_sub(2);
    let mut anchors = Vec::new();
    let doc = chat_doc(&ix, si, &a.blocks, checked(a.chat_tools), checked(a.chat_think), checked(a.chat_redact), cols, &mut anchors);
    let top_tag = if keep { tv::tag_at(a.chat_view, tv::top(a.chat_view)) } else { None };
    tv::set_doc(a.chat_view, doc, keep);
    a.anchors = anchors;
    if let Some(t) = top_tag.filter(|&t| t != TAG_NONE) {
        if let Some(l) = tv::line_of_tag(a.chat_view, t) {
            tv::set_top(a.chat_view, l);
        }
    }
    set_text(a.chat_info, &prompt_count(&a.blocks));
}

/// `7 prompts`, or `7 prompts (+3 rewound)` when the user went back on some.
fn prompt_count(blocks: &[Block]) -> String {
    let rewound = blocks.iter().filter(|b| b.kind == B::User && b.flags & SUPERSEDED != 0).count();
    let live = blocks.iter().filter(|b| b.kind == B::User).count() - rewound;
    match rewound {
        0 => plural(live, "prompt", "prompts"),
        _ => format!("{} (+{rewound} rewound)", plural(live, "prompt", "prompts")),
    }
}

/// The first line showing block `bi`, or the nearest visible one after it.
unsafe fn line_for_block(view: HWND, bi: u32) -> Option<usize> {
    (bi..bi + 400).find_map(|b| tv::line_of_tag(view, b)).or_else(|| (0..bi).rev().find_map(|b| tv::line_of_tag(view, b)))
}

unsafe fn jump_prompt(forward: bool) {
    let a = app();
    let cur = tv::current(a.chat_view);
    let next = if forward { a.anchors.iter().find(|&&l| l > cur) } else { a.anchors.iter().rev().find(|&&l| l < cur) };
    if let Some(&l) = next {
        tv::goto(a.chat_view, l, true);
    }
}

unsafe fn jump_to_chat(si: u32, at: Option<u64>) {
    let a = app();
    show_page(PAGE_CHAT);
    set_text(a.chat_filter, "");
    if a.ix.as_ref().is_some_and(|ix| ix.sessions.get(si as usize).is_some_and(|s| s.sub)) {
        set_check(a.chat_sub, true);
    }
    refresh_chats();
    a.chat_jump = at;
    if let Some(p) = a.chats.iter().position(|&x| x == si) {
        select_row(a.chat_list, p);
    }
}

/// Export...: a menu of what to include, each with its size in tokens, then where to save it.
unsafe fn export_chat() {
    let a = app();
    let (Some(ix), Some(c)) = (a.ix.clone(), a.current_chat) else {
        msg("Select a chat first.", MB_ICONINFORMATION);
        return;
    };
    if a.blocks_for != Some(c) {
        msg("The chat is still loading. Try again in a moment.", MB_ICONINFORMATION);
        return;
    }
    let s = &ix.sessions[c as usize];
    const PAGE: u32 = 4;
    let labels: Vec<String> = Level::EACH
        .iter()
        .map(|l| format!("Markdown: {} (about {} tokens)", l.describe(), commas(export::estimate(s, &a.blocks, *l))))
        .collect();
    let items: Vec<(u32, &str, bool)> = vec![
        (1, &labels[0], false),
        (2, &labels[1], false),
        (3, &labels[2], false),
        (0, "", false),
        (PAGE, "Web page: everything, with tool output folded away", false),
    ];
    let pick = tray::menu(a.hwnd, &items, false);
    if pick == 0 {
        return;
    }
    let (level, format) = if pick == PAGE { (Level::All, Format::Html) } else { (Level::EACH[pick as usize - 1], Format::Markdown) };
    // The save dialog lets messages through, and a rescan finishing meanwhile can replace the loaded chat.
    let blocks = a.blocks.clone();
    let filter = match format {
        Format::Markdown => "Markdown|*.md|All files|*.*|",
        Format::Html => "Web page|*.html|All files|*.*|",
    };
    let Some(p) = save_dialog(&format!("{}.{}", s.title, format.extension()), filter, format.extension(), None) else { return };
    let hide = checked(a.chat_redact);
    let short: String = s.id().chars().take(8).collect();
    let e = export::write(s, &short, &blocks, level, format, if hide { a.redactor.as_ref() } else { None }, now_ms());
    if std::fs::write(&p, &e.text).is_err() {
        msg("Could not write the file.", MB_ICONERROR);
        return;
    }
    let size = if format == Format::Markdown { format!(", about {} tokens", commas(e.tokens())) } else { String::new() };
    // Never silent about secrets in a file that may be passed on.
    let secrets = match (hide, e.hidden, redact::count_secrets(e.text.as_bytes())) {
        (true, 0, _) | (false, _, 0) => String::new(),
        (true, n, _) => format!(" {} hidden.", plural(n, "secret", "secrets")),
        (false, _, n) => {
            format!(" It contains {}: Hide secrets masks them.", plural(n as usize, "key-shaped string", "key-shaped strings"))
        }
    };
    status(&format!("Exported to {p}{size}.{secrets}"));
}

/// Opens a terminal in the chat's project folder running the agent's resume command.
unsafe fn resume_chat() {
    let a = app();
    let (Some(ix), Some(c)) = (a.ix.clone(), a.current_chat) else { return };
    let s = &ix.sessions[c as usize];
    let Some(cmd) = (agents::get(s.agent).resume)(s) else {
        msg(
            &format!(
                "{} has no command for reopening a chat. Continue... starts a new chat from this one instead.",
                agents::get(s.agent).product
            ),
            MB_ICONINFORMATION,
        );
        return;
    };
    // The command holds the chat's id, which comes from a log: it goes to a terminal only if it is plain.
    if !handoff::plain_command(&cmd) {
        msg(
            "This chat's id has characters that are not safe to give a terminal, so it is not resumed from here. Continue... starts a new chat from it instead.",
            MB_ICONINFORMATION,
        );
        return;
    }
    // The folder is pasted into a shell only if it is a real folder with nothing a shell would read in it.
    let real_dir = !s.cwd.contains(['"', '%']) && Path::new(&s.cwd).is_dir();
    let full = if real_dir { format!("cd /d \"{}\" && {cmd}", s.cwd) } else { cmd.clone() };
    copy_text(&full);
    if vault::is_kept(&s.file) && vault::put_back(Path::new(&s.file)).is_none() {
        msg("Could not copy the transcript back to its original location.", MB_ICONERROR);
        return;
    }
    if !Path::new(&s.cwd).is_dir() {
        msg(&format!("Project folder not found:\n{}\n\nThe resume command was copied to the clipboard.", s.cwd), MB_ICONINFORMATION);
        return;
    }
    const NEW_CONSOLE: u32 = 0x10;
    let wt = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft\\WindowsApps\\wt.exe")).filter(|p| p.exists());
    let started = match wt {
        // Windows Terminal reads `;` as the start of another command, even inside an argument.
        Some(wt) => std::process::Command::new(wt).args(["-d", &s.cwd.replace(';', "\\;"), "cmd", "/k", &cmd]).spawn().is_ok(),
        None => std::process::Command::new("cmd.exe").args(["/k", &cmd]).current_dir(&s.cwd).creation_flags(NEW_CONSOLE).spawn().is_ok(),
    };
    status(&if started { format!("Opened a terminal: {cmd}") } else { format!("Could not open a terminal. Command copied: {full}") });
}

/// Starts a fresh chat that picks up where this one left off. The brief of this chat goes to a file and the
/// new chat is pointed at it. Unlike Resume, this works across agents, on chats the agent has deleted, and
/// without loading the old conversation back into the agent's context.
unsafe fn continue_chat() {
    let a = app();
    let (Some(ix), Some(c)) = (a.ix.clone(), a.current_chat) else {
        msg("Select a chat first.", MB_ICONINFORMATION);
        return;
    };
    let s = &ix.sessions[c as usize];
    const COPY_BRIEF: u32 = 10;
    const COPY_PROMPT: u32 = 11;
    // An agent that is not installed is shown greyed out, so the menu also says what is available.
    let labels: Vec<String> = handoff::TARGETS.iter().map(|(name, _)| format!("In {name}")).collect();
    let mut items: Vec<(u32, &str, bool)> = Vec::new();
    for (i, (_, program)) in handoff::TARGETS.iter().enumerate() {
        items.push((on(handoff::on_path(program), i as u32 + 1), &labels[i], false));
    }
    items.extend([(0, "", false), (COPY_BRIEF, "Copy the brief", false), (COPY_PROMPT, "Copy a prompt for any agent", false)]);
    let pick = tray::menu(a.hwnd, &items, false);
    if pick == 0 {
        return;
    }
    let h = match handoff::prepare(s, ttk_core::brief::DEFAULT_BUDGET, handoff::on_path("ttk")) {
        Ok(h) => h,
        Err(_) => {
            msg("Could not write the brief to the data folder.", MB_ICONERROR);
            return;
        }
    };
    let size = format!("about {} tokens", commas(h.brief.len() / 4));
    if pick == COPY_BRIEF {
        copy_text(&h.brief);
        status(&format!("Copied the brief ({size}). Secrets are masked."));
        return;
    }
    if pick == COPY_PROMPT {
        copy_text(&h.prompt);
        status(&format!("Copied a prompt that points at the brief ({size}). Paste it into a new chat."));
        return;
    }
    let (name, program) = handoff::TARGETS[pick as usize - 1];
    if !Path::new(&s.cwd).is_dir() {
        copy_text(&h.prompt);
        let place = if s.cwd.is_empty() {
            "The log does not say which folder this chat worked in.".to_string()
        } else {
            format!("Project folder not found:\n{}", s.cwd)
        };
        msg(
            &format!(
                "{place}\n\nA prompt that points at the brief was copied to the clipboard. Start {name} in the right folder and paste it."
            ),
            MB_ICONINFORMATION,
        );
        return;
    }
    // A small script keeps the prompt out of two layers of command-line quoting.
    let script = h.file.with_extension(format!("{program}.cmd"));
    // Every argument is quoted, and a percent sign is doubled so the script does not read it as a variable.
    // A quote cannot be in a Windows path or in the prompt, but the folder comes from a log, so make sure.
    let quote = |x: &str| format!("\"{}\"", x.replace('"', "").replace('%', "%%"));
    let args: Vec<String> = handoff::arguments(program, &h).iter().map(|x| quote(x)).collect();
    let cd = if s.cwd.is_empty() || s.cwd.contains('"') { String::new() } else { format!("cd /d {}\r\n", quote(&s.cwd)) };
    let body = format!("@echo off\r\n{cd}{program} {}\r\n", args.join(" "));
    if std::fs::write(&script, body).is_err() {
        msg("Could not write to the data folder.", MB_ICONERROR);
        return;
    }
    const NEW_CONSOLE: u32 = 0x10;
    // The script is started by its bare name from its own folder, and changes to the project folder itself, so
    // neither path is read by a shell: only a name of letters, digits and dots is.
    let (Some(dir), Some(name)) = (script.parent(), script.file_name().map(|n| n.to_string_lossy().to_string())) else { return };
    let wt = std::env::var_os("LOCALAPPDATA").map(|l| PathBuf::from(l).join("Microsoft\\WindowsApps\\wt.exe")).filter(|p| p.exists());
    let started = match wt {
        Some(wt) => {
            std::process::Command::new(wt).args(["-d", &dir.to_string_lossy().replace(';', "\\;"), "cmd", "/k", &name]).spawn().is_ok()
        }
        None => std::process::Command::new("cmd.exe").args(["/k", &name]).current_dir(dir).creation_flags(NEW_CONSOLE).spawn().is_ok(),
    };
    if started {
        status(&format!("Opened {name} with a brief of this chat ({size})."));
    } else {
        copy_text(&h.prompt);
        status("Could not open a terminal. A prompt that points at the brief was copied instead.");
    }
}

/// Double-click in a chat: a file in the header opens its versions. A tool call shows or hides its output
/// while Tool details is off; otherwise, or when it has none, it opens the file it names.
unsafe fn chat_dblclick(view: HWND) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let line = tv::current(view);
    let Some(tag) = tv::tag_at(view, line) else { return };
    if tag == TAG_MORE && view == a.chat_view {
        a.chat_files_open = !a.chat_files_open;
        render_chat(false);
        return;
    }
    let call = a.blocks.get(tag as usize).filter(|b| b.kind == B::Tool);
    let has_output = call.is_some() && chat::calls_of(&a.blocks).iter().zip(&a.blocks).any(|(&c, b)| c == tag && b.kind == B::Detail);
    if view == a.chat_view && call.is_some() && has_output && !checked(a.chat_tools) {
        if !a.open_calls.remove(&tag) {
            a.open_calls.insert(tag);
        }
        render_chat(true);
        if let Some(l) = tv::line_of_tag(view, tag) {
            tv::goto(view, l, true);
        }
        return;
    }
    if tag != TAG_NONE && tag & TAG_FILE != 0 {
        jump_to_files(tag & !TAG_FILE);
        return;
    }
    if view == a.find_view {
        if let (Some(si), true) = (a.find_session, tag != TAG_NONE) {
            let off = a.find_blocks.get(tag as usize).map(|b| b.off);
            jump_to_chat(si, off);
        }
        return;
    }
    let text = tv::line_text(view, line);
    let Some(si) = a.current_chat else { return };
    let cwd = &ix.sessions[si as usize].cwd;
    let arg = text.trim_start_matches("> ").split_once(": ").map(|x| x.1).unwrap_or("").trim_end_matches(" ...").trim();
    let path =
        scan::normalize(arg).or_else(|| (!cwd.is_empty()).then(|| format!("{}\\{}", cwd.trim_end_matches('\\'), arg.replace('/', "\\"))));
    if let Some(e) = path.and_then(|p| a.path_ix.get(&p.to_lowercase()).copied()) {
        jump_to_files(e);
    }
}

// ---------------------------------------------------------------- Search

unsafe fn run_search() {
    let a = app();
    let Some(ix) = a.ix.clone() else {
        status("Scan in progress.");
        return;
    };
    let q = text_of(a.find_q);
    // Without words, "Only my prompts" lists every prompt: a history of what was asked, in every agent.
    let prompts = checked(a.find_prompts);
    if q.trim().is_empty() && !prompts {
        SetFocus(a.find_q);
        return;
    }
    a.find_terms = search::terms(&q);
    a.searched = true;
    let mine = a.search_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let gen = a.search_gen.clone();
    let tools = checked(a.find_tools);
    let doing = if prompts {
        "Reading your prompts...".to_string()
    } else {
        format!("Searching {}...", plural(ix.sessions.len(), "transcript", "transcripts"))
    };
    set_text(a.find_info, &doing);
    let hwnd = Ptr(a.hwnd);
    let held = held_now(&ix);
    std::thread::spawn(move || {
        let only = held.as_deref().map(Vec::as_slice);
        let r = if prompts {
            search::prompts(&ix.sessions, only, &q, &gen, mine)
        } else {
            search::run(&ix.sessions, only, &q, tools, &gen, mine)
        };
        if let Some(r) = r {
            hwnd.post(WM_SEARCH_DONE, mine as usize, r);
        }
    });
}

unsafe fn on_search_done(r: search::Results) {
    let a = app();
    a.hits = r.hits;
    clear_selection(a.find_list);
    set_count(a.find_list, a.hits.len());
    let secs = ttk_core::words::seconds(r.millis);
    let info = if checked(a.find_prompts) {
        match (a.hits.len(), a.find_terms.is_empty()) {
            (0, _) => "No prompt has those words.".to_string(),
            (n, every) => format!(
                "{}{} in {} ({secs} s){}",
                if every { "Every prompt you typed: " } else { "" },
                plural(n, "prompt", "prompts"),
                plural(r.chats, "chat", "chats"),
                if r.capped { ", the newest 50,000 shown" } else { "" }
            ),
        }
    } else if a.hits.is_empty() {
        if checked(a.find_tools) {
            "No matches.".to_string()
        } else {
            "No matches. Tool output was not searched.".to_string()
        }
    } else {
        format!(
            "{} in {} ({} s){}",
            plural(a.hits.len(), "match", "matches"),
            plural(r.chats, "chat", "chats"),
            ttk_core::words::seconds(r.millis),
            if r.capped { ", first 5,000 shown" } else { "" }
        )
    };
    set_text(a.find_info, &info);
    tv::set_marks(a.find_view, &a.find_terms);
    if !a.hits.is_empty() {
        select_row(a.find_list, 0);
    } else {
        tv::set_doc(a.find_view, Doc::default(), false);
    }
}

unsafe fn show_hit() {
    let a = app();
    let Some(h) = first_selected(a.find_list).and_then(|r| a.hits.get(r)) else { return };
    let si = h.session;
    if a.find_session == Some(si) {
        render_find(search::locate(h, &a.find_blocks).unwrap_or(0));
        return;
    }
    let Some(ix) = a.ix.clone() else { return };
    a.find_pending = Some((h.block, h.turn));
    a.find_gen += 1;
    let gen = a.find_gen as usize;
    let hwnd = Ptr(a.hwnd);
    std::thread::spawn(move || {
        let b = chat::load(&ix.sessions[si as usize]);
        hwnd.post(WM_FIND_CHAT_DONE, gen, (si, b));
    });
}

/// Copies the selected match's whole message. Its chat is read for the preview when the match is selected.
unsafe fn copy_hit() {
    let a = app();
    let Some(h) = first_selected(a.find_list).and_then(|r| a.hits.get(r)) else {
        status("Select a match first.");
        return;
    };
    let text = (a.find_session == Some(h.session))
        .then(|| search::locate(h, &a.find_blocks))
        .flatten()
        .and_then(|bi| a.find_blocks.get(bi as usize))
        .map(|b| b.text.clone());
    let Some(t) = text else {
        status("The chat is still loading. Try again in a moment.");
        return;
    };
    let t = if checked(a.chat_redact) { a.redact(&t) } else { t };
    copy_text(&t);
    let what = if h.kind == B::User { "the prompt" } else { "the message" };
    status(&format!("Copied {what} ({} characters).", commas(t.chars().count())));
}

unsafe fn render_find(bi: u32) {
    let a = app();
    let (Some(ix), Some(si)) = (a.ix.clone(), a.find_session) else { return };
    let cols = tv::columns(a.find_view).saturating_sub(2);
    let mut anchors = Vec::new();
    let doc = chat_doc(&ix, si, &a.find_blocks, true, true, checked(a.chat_redact), cols, &mut anchors);
    tv::set_doc(a.find_view, doc, false);
    if let Some(l) = line_for_block(a.find_view, bi) {
        tv::goto(a.find_view, l, true);
    }
}

// ---------------------------------------------------------------- vault and settings

unsafe fn start_vault(manual: bool) {
    let a = app();
    if a.busy_vault || !settings::get().vault {
        return;
    }
    a.busy_vault = true;
    if manual {
        set_text(a.set_vault_status, "Backing up...");
    }
    let hwnd = Ptr(a.hwnd);
    std::thread::spawn(move || {
        let r = vault::sync();
        hwnd.post(WM_VAULT_DONE, usize::from(manual), r);
    });
}

/// Asks GitHub for the latest release on a background thread. `manual` is true when the user clicked.
unsafe fn start_update_check(manual: bool) {
    let a = app();
    let Some(repo) = update::repository() else { return };
    if a.busy_update {
        return;
    }
    a.busy_update = true;
    a.update_tried = now_ms();
    if manual {
        set_text(a.set_update_note, "Checking...");
        EnableWindow(a.set_update_now, 0);
    }
    let hwnd = Ptr(a.hwnd);
    std::thread::spawn(move || {
        let r = crate::net::latest_release(&repo);
        hwnd.post(WM_UPDATE_DONE, usize::from(manual), r);
    });
}

unsafe fn on_update_done(r: Result<update::Release, String>, manual: bool) {
    let a = app();
    a.busy_update = false;
    let current = env!("CARGO_PKG_VERSION");
    let mut page = None;
    let say = match r {
        Ok(rel) => {
            settings::update(|s| s.last_update_check = now_ms());
            if update::is_newer(&rel.version, current) {
                page = Some(rel.page.clone());
                let ask = format!("Transcript Toolkit {} is available. You have {current}.\n\nOpen its page on GitHub?", rel.version);
                a.update_found = Some(rel);
                ask
            } else {
                a.update_found = None;
                format!("You have the latest version, {current}.")
            }
        }
        Err(e) => format!("Could not check for a new version. {e}"),
    };
    // Settings and the status bar show the result whether or not anyone clicked.
    fill_update();
    set_status();
    if manual {
        let flags = if page.is_some() { MB_YESNO } else { MB_OK };
        if msg(&say, flags | MB_ICONINFORMATION) == IDYES {
            if let Some(p) = page {
                open_path(&p);
            }
        }
    }
}

/// The update part of Settings: the weekly switch, the button, and what the last check found.
unsafe fn fill_update() {
    let a = app();
    let s = settings::get();
    set_check(a.set_update_auto, s.update_check);
    let known = update::repository().is_some();
    EnableWindow(a.set_update_auto, i32::from(known));
    EnableWindow(a.set_update_now, i32::from(known && !a.busy_update));
    let (button, note) = match (&a.update_found, known) {
        (_, false) => ("Check now", "This build does not say where it was published.".to_string()),
        (Some(r), true) => ("Open page", format!("Version {} is available.", r.version)),
        (None, true) if s.last_update_check > 0 => ("Check now", format!("Last checked {}.", when(s.last_update_check))),
        (None, true) => ("Check now", "Asks GitHub for the latest release. Nothing else is sent.".to_string()),
    };
    set_text(a.set_update_now, button);
    set_text(a.set_update_note, &note);
}

unsafe fn on_vault_done(r: vault::Report, manual: bool) {
    let a = app();
    a.busy_vault = false;
    if r.busy {
        // A `ttk` command was updating the vault at the same moment; it did the work.
        if manual {
            status("The vault is being updated by ttk at the moment. Try again shortly.");
        }
        return;
    }
    let before = settings::get().orphans;
    let total = r.orphan_total();
    let s = settings::update(|s| {
        s.orphans = total;
        s.last_backup = now_ms();
    });
    if total > before && s.notify && a.tray_on {
        let new = total - before;
        let names: Vec<&str> = (0..r.orphans.len()).filter(|&i| r.orphans[i] > 0).map(|i| agents::get(i as u8).product).collect();
        tray::balloon(
            a.hwnd,
            "Transcripts deleted",
            &format!("{} deleted {}. Copies are in the vault.", names.join(" and "), plural(new, "transcript", "transcripts")),
        );
    }
    if manual {
        status(&format!("Vault updated: {} added.", plural(r.added, "file", "files")));
    }
    if total > before && IsWindowVisible(a.hwnd) != 0 {
        start_scan();
    }
    a.vault_report = Some(r);
    if a.page == PAGE_SET {
        fill_settings();
    }
}

unsafe fn apply_timer() {
    let a = app();
    let s = settings::get();
    KillTimer(a.hwnd, TIMER_VAULT);
    if s.vault {
        SetTimer(a.hwnd, TIMER_VAULT, s.interval_min.max(1) * 60_000, None);
    }
}

/// The tray icon is there whenever the app is meant to keep running in the background.
unsafe fn apply_tray() {
    let a = app();
    let s = settings::get();
    let want = s.autostart || s.tray_close;
    if want && !a.tray_on {
        tray::add(a.hwnd, a.small_icon, "Transcript Toolkit");
        a.tray_on = true;
    } else if !want && a.tray_on {
        tray::remove(a.hwnd);
        a.tray_on = false;
    }
}

unsafe fn set_vault(on: bool) {
    settings::update(|s| s.vault = on);
    apply_timer();
    if on {
        start_vault(true);
    }
    update_note();
    set_status();
}

unsafe fn set_autostart(on: bool) {
    if !tray::set_autostart(on) {
        msg("Could not change the Windows startup entry.", MB_ICONERROR);
        return;
    }
    settings::update(|s| s.autostart = on);
    apply_tray();
}

unsafe fn fill_settings() {
    let a = app();
    let s = settings::get();
    set_check(a.set_vault, s.vault);
    let days = vault::claude_cleanup_days();
    set_text(
        a.set_vault_note,
        &format!(
            "Claude Code deletes transcripts older than {days} days. The vault keeps a copy of each transcript until you delete it. Most copies are hard links, which use no extra disk space while the original exists; a file an agent is still rewriting is copied until it settles."
        ),
    );
    set_text(a.set_dir, &vault::dir().to_string_lossy());
    for (i, &h) in a.set_agents.iter().enumerate() {
        set_check(h, s.agents.get(i).copied().unwrap_or(true));
    }
    let iv = INTERVALS.iter().position(|&m| m >= s.interval_min).unwrap_or(1);
    SendMessageW(a.set_interval, CB_SETCURSEL_, iv, 0);
    let last = if s.last_backup > 0 { when(s.last_backup) } else { "never".to_string() };
    let detail = match &a.vault_report {
        Some(r) => {
            format!("{} in the vault, {} with no original.", plural(r.kept + r.orphan_total(), "file", "files"), commas(r.orphan_total()))
        }
        None => format!("{} with no original.", plural(s.orphans, "transcript", "transcripts")),
    };
    set_text(a.set_vault_status, &if s.vault { format!("Last updated: {last}\r\n{detail}") } else { "Vault is off.".to_string() });
    for h in [a.set_dir_change, a.set_backup, a.set_interval].into_iter().chain(a.set_agents) {
        EnableWindow(h, i32::from(s.vault));
    }
    set_check(a.set_autostart, s.autostart);
    set_check(a.set_trayclose, s.tray_close);
    set_check(a.set_notify, s.notify);
    set_check(a.set_redact, s.redact);
    set_check(a.set_noise, s.noise);
    set_text(a.set_data_note, &format!("Index, settings and vault:\r\n{}", scan::app_dir().display()));
    fill_update();
    SendMessageW(a.set_sources, LB_RESETCONTENT_, 0, 0);
    for ag in agents::ALL.iter() {
        let p = (ag.shown)(&(ag.home)());
        let st = if p.is_dir() { "" } else { "  (not found)" };
        SendMessageW(a.set_sources, LB_ADDSTRING_, 0, w(&format!("{}: {}{st}", ag.product, p.display())).as_ptr() as isize);
    }
    for r in &s.roots {
        SendMessageW(a.set_sources, LB_ADDSTRING_, 0, w(&format!("Added: {r}")).as_ptr() as isize);
    }
}

unsafe fn add_roots(paths: Vec<String>) {
    let mut added = 0;
    settings::update(|s| {
        for p in paths {
            if !s.roots.iter().any(|r| r.eq_ignore_ascii_case(&p)) {
                s.roots.push(p);
                added += 1;
            }
        }
    });
    status(&format!("Added {}. Scanning...", plural(added, "folder", "folders")));
    if app().page == PAGE_SET {
        fill_settings();
    }
    start_scan();
}

/// Hides the window to the tray and lets go of the index, so the background process stays tiny.
unsafe fn hide_to_tray() {
    let a = app();
    save_window();
    ShowWindow(a.hwnd, SW_HIDE);
    a.ix = None;
    a.path_ix = HashMap::new();
    for h in [a.rec_list, a.rec_proj, a.file_list, a.ver_list, a.chat_list, a.find_list] {
        set_count(h, 0);
    }
    a.rec.clear();
    a.projs.clear();
    a.files.clear();
    a.chats.clear();
    a.versions = Vec::new();
    a.blocks = Vec::new();
    a.blocks_for = None;
    forget_pending();
    a.find_blocks = Vec::new();
    a.hits = Vec::new();
    a.current_chat = None;
    a.current_file = None;
    for v in [a.rec_preview, a.file_view, a.chat_view, a.find_view] {
        tv::set_doc(v, Doc::default(), false);
    }
    SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
}

unsafe fn show_window() {
    let a = app();
    ShowWindow(a.hwnd, if IsIconic(a.hwnd) != 0 { SW_RESTORE } else { SW_SHOW });
    SetForegroundWindow(a.hwnd);
    if a.ix.is_none() {
        start_scan();
    }
}

unsafe fn save_window() {
    let a = app();
    if IsWindowVisible(a.hwnd) == 0 || IsIconic(a.hwnd) != 0 {
        return;
    }
    let max = IsZoomed(a.hwnd) != 0;
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(a.hwnd, &mut r);
    settings::update(|s| {
        s.maximized = max;
        if !max {
            s.win = Some((r.left, r.top, r.right - r.left, r.bottom - r.top));
        }
    });
}

// ---------------------------------------------------------------- commands

unsafe fn on_command(id: isize, code: u32, from: HWND) {
    let a = app();
    match (id, code) {
        (ID_PROJ, c) if c == CBN_SELCHANGE_ => {
            let at = SendMessageW(a.proj_box, CB_GETCURSEL_, 0, 0);
            if let Some(&p) = usize::try_from(at).ok().and_then(|i| a.proj_items.get(i)) {
                choose_project(p);
            }
        }
        (ID_STATUS, STN_CLICKED) => {
            let page = status_target();
            if page != 0 {
                show_page(page);
            }
        }
        (ID_INTRO_START, _) => {
            let (v, bg) = (checked(a.intro_vault), checked(a.intro_bg));
            settings::update(|s| s.intro_seen = true);
            if bg != settings::get().autostart {
                set_autostart(bg);
            }
            if v != settings::get().vault {
                set_vault(v);
            }
            show_page(PAGE_CHAT);
        }
        (ID_HELP, _) | (ID_SET_INTRO, _) => show_page(PAGE_INTRO),
        (ID_RESCAN, _) => start_scan(),
        (ID_ADD, _) | (ID_SET_ADD, _) => {
            if let Some(d) = pick_folder("Select a folder that contains transcripts, such as a .claude backup or a WSL home folder.") {
                add_roots(vec![d]);
            }
        }
        (ID_REC_FILTER, c) if c == EN_CHANGE => refresh_rec(),
        (ID_REC_NOISE, _) => {
            settings::update(|s| s.noise = checked(a.rec_noise));
            refresh_rec();
        }
        (ID_REC_RESTORE, _) => do_restore(false),
        (ID_REC_PUTBACK, _) => do_restore(true),
        (ID_REC_KEEP, _) => {
            set_vault(true);
            if !settings::get().autostart
                && msg("Vault turned on.\n\nAlso start Transcript Toolkit with Windows? It runs in the notification area and keeps the vault up to date.", MB_YESNO | MB_ICONQUESTION) == IDYES
            {
                set_autostart(true);
            }
        }
        (ID_REC_OPEN, _) => {
            if let Some(&e) = first_selected(a.rec_list).and_then(|r| a.rec.get(r)) {
                jump_to_files(e);
            }
        }
        (ID_REC_PREVIEW, c) if c as usize == tv::DBLCLK => {
            if let Some(&e) = first_selected(a.rec_list).and_then(|r| a.rec.get(r)) {
                jump_to_files(e);
            }
        }
        (ID_FILE_FILTER, c) if c == EN_CHANGE => refresh_files(),
        (ID_FILE_MISSING, _) => refresh_files(),
        (ID_FILE_MODE, c) if c == CBN_SELCHANGE_ => show_version(),
        (ID_FILE_COPY, _) => tv::copy(a.file_view),
        (ID_FILE_SAVE, _) => save_version(),
        (ID_CHAT_FILTER, c) if c == EN_CHANGE => refresh_chats(),
        (ID_CHAT_SUB, _) => refresh_chats(),
        (ID_CHAT_TOOLS, _) | (ID_CHAT_THINK, _) | (ID_CHAT_REDACT, _) => render_chat(true),
        (ID_CHAT_COPY, _) => tv::copy(a.chat_view),
        (ID_CHAT_EXPORT, _) => export_chat(),
        (ID_CHAT_PREV, _) => jump_prompt(false),
        (ID_CHAT_NEXT, _) => jump_prompt(true),
        (ID_CHAT_RESUME, _) => resume_chat(),
        (ID_CHAT_CONTINUE, _) => continue_chat(),
        (ID_CHAT_VIEW, c) | (ID_FIND_VIEW, c) if c as usize == tv::DBLCLK => chat_dblclick(from),
        (ID_FIND_GO, _) => run_search(),
        (ID_FIND_OPEN, _) => {
            if let Some(h) = first_selected(a.find_list).and_then(|r| a.hits.get(r)) {
                let si = h.session;
                let off = if a.find_session == Some(si) {
                    search::locate(h, &a.find_blocks).and_then(|bi| a.find_blocks.get(bi as usize)).map(|b| b.off)
                } else {
                    None
                };
                jump_to_chat(si, off);
            }
        }
        (ID_FIND_COPY, _) => copy_hit(),
        (ID_FIND_PROMPTS, _) => {
            // Tool output is never part of a prompt.
            EnableWindow(a.find_tools, i32::from(!checked(a.find_prompts)));
            run_search();
        }
        (ID_SET_VAULT, _) => set_vault(checked(a.set_vault)),
        (ID_SET_DIR_CHANGE, _) => {
            if let Some(d) =
                pick_folder("Select a folder for the vault. A folder on the same drive as your user profile lets copies be hard links.")
            {
                settings::update(|s| s.vault_dir = d);
                start_vault(true);
                msg("The vault now uses the new folder. Copies in the old folder were not moved.", MB_ICONINFORMATION);
            }
        }
        (ID_SET_DIR_OPEN, _) => {
            let d = vault::dir();
            let _ = std::fs::create_dir_all(&d);
            open_path(&d.to_string_lossy());
        }
        (i, _) if (ID_SET_AG0..ID_SET_AG0 + agents::COUNT as isize).contains(&i) => {
            let on = checked(from);
            settings::update(|s| s.agents[(i - ID_SET_AG0) as usize] = on);
        }
        (ID_SET_INTERVAL, c) if c == CBN_SELCHANGE_ => {
            let i = SendMessageW(a.set_interval, CB_GETCURSEL_, 0, 0).clamp(0, 4) as usize;
            settings::update(|s| s.interval_min = INTERVALS[i]);
            apply_timer();
        }
        (ID_SET_BACKUP, _) => start_vault(true),
        (ID_SET_AUTOSTART, _) => set_autostart(checked(a.set_autostart)),
        (ID_SET_TRAYCLOSE, _) => {
            settings::update(|s| s.tray_close = checked(a.set_trayclose));
            apply_tray();
        }
        (ID_SET_NOTIFY, _) => {
            settings::update(|s| s.notify = checked(a.set_notify));
        }
        (ID_SET_REDACT, _) => {
            let on = checked(a.set_redact);
            settings::update(|s| s.redact = on);
            set_check(a.chat_redact, on);
        }
        (ID_SET_NOISE, _) => {
            let on = checked(a.set_noise);
            settings::update(|s| s.noise = on);
            set_check(a.rec_noise, on);
            refresh_rec();
        }
        (ID_SET_DATA, _) => open_path(&scan::app_dir().to_string_lossy()),
        (ID_SET_UPDATE_AUTO, _) => {
            let on = checked(a.set_update_auto);
            settings::update(|s| s.update_check = on);
        }
        (ID_SET_UPDATE_NOW, _) => match a.update_found.as_ref().map(|r| r.page.clone()) {
            // A newer version was already found: the button opens its page.
            Some(page) => open_path(&page),
            None => start_update_check(true),
        },
        (ID_SET_REMOVE, _) => {
            // The list shows one row per agent first, then the added folders.
            let Ok(i) = usize::try_from(SendMessageW(a.set_sources, LB_GETCURSEL_, 0, 0)) else { return };
            if i < agents::COUNT {
                msg(
                    "Only added folders can be removed. An agent's own folder is where it keeps its chats; turn the agent off under Vault, Agents to stop keeping them.",
                    MB_ICONINFORMATION,
                );
                return;
            }
            settings::update(|s| {
                if i - agents::COUNT < s.roots.len() {
                    s.roots.remove(i - agents::COUNT);
                }
            });
            fill_settings();
            start_scan();
        }
        _ => {}
    }
}

// ---------------------------------------------------------------- list views

unsafe fn put(dst: *mut u16, cap: i32, s: &str) {
    if dst.is_null() || cap <= 0 {
        return;
    }
    let mut i = 0usize;
    for u in s.encode_utf16() {
        if i as i32 >= cap - 1 {
            break;
        }
        *dst.add(i) = u;
        i += 1;
    }
    *dst.add(i) = 0;
}

unsafe fn disp_text(id: isize, row: usize, col: i32) -> String {
    let a = app();
    let Some(ix) = &a.ix else { return String::new() };
    match id {
        ID_REC_PROJ => {
            let Some(r) = a.projs.get(row) else { return String::new() };
            match (col, r.id) {
                (0, None) => "All projects".to_string(),
                (0, Some(p)) if r.here == 0 => format!("{} (folder gone)", ix.projects[p as usize].name),
                (0, Some(p)) => ix.projects[p as usize].name.clone(),
                _ => commas(r.files),
            }
        }
        ID_REC_LIST => {
            let Some(e) = a.rec.get(row).map(|&i| &ix.entries[i as usize]) else { return String::new() };
            match col {
                0 => e.path[e.name..].to_string(),
                1 => rel_dir(ix, e, a.proj_sel.is_none()),
                2 => agents::get(e.agent).name.to_string(),
                3 => when(e.last),
                4 => e.q.name().to_string(),
                _ => if e.deleted {
                    "deleted by agent"
                } else if e.folder_gone {
                    "folder gone"
                } else {
                    "missing"
                }
                .to_string(),
            }
        }
        ID_FILE_LIST => {
            let Some(e) = a.files.get(row).map(|&i| &ix.entries[i as usize]) else { return String::new() };
            match col {
                0 => e.path[e.name..].to_string(),
                1 => e.evs.len().to_string(),
                _ => match e.disk {
                    Disk::Present => "yes",
                    Disk::Missing => "no",
                    Disk::Unknown => "?",
                }
                .to_string(),
            }
        }
        ID_VER_LIST => {
            let n = a.versions.len();
            let Some(v) = n.checked_sub(1 + row).and_then(|i| a.versions.get(i)) else { return String::new() };
            let Some(s) = ix.sessions.get(v.session as usize) else { return String::new() };
            match col {
                0 => when(v.ts),
                1 => agents::get(s.agent).name.to_string(),
                2 => v.label.to_string(),
                3 => v.q.name().to_string(),
                _ => s.title.clone(),
            }
        }
        ID_CHAT_LIST => {
            let Some(s) = a.chats.get(row).map(|&i| &ix.sessions[i as usize]) else { return String::new() };
            match col {
                0 if vault::is_kept(&s.file) => format!("[kept] {}", s.title),
                0 => s.title.clone(),
                1 => s.project.clone(),
                2 => agents::get(s.agent).name.to_string(),
                _ => date(s.when()),
            }
        }
        ID_FIND_LIST => {
            let Some(h) = a.hits.get(row) else { return String::new() };
            let Some(s) = ix.sessions.get(h.session as usize) else { return String::new() };
            match col {
                0 => when(if h.ts > 0 { h.ts } else { s.when() }),
                1 => agents::get(s.agent).name.to_string(),
                2 => s.title.clone(),
                _ => {
                    let who = match h.kind {
                        B::User if h.flags & SUPERSEDED != 0 => "You (rewound): ",
                        B::User => "You: ",
                        B::Agent => "Agent: ",
                        B::Think => "Thinking: ",
                        B::Tool => "Tool: ",
                        B::Detail => "Output: ",
                        _ => "",
                    };
                    let t = if checked(a.chat_redact) { a.redact(&h.snippet) } else { h.snippet.clone() };
                    format!("{who}{t}")
                }
            }
        }
        _ => String::new(),
    }
}

fn q_color(t: Q) -> u32 {
    match t {
        Q::Exact => C_EXACT,
        Q::Replayed => C_REPLAYED,
        Q::Partial => C_PARTIAL,
        Q::None => 0x0080_8080,
    }
}

unsafe fn row_q(id: isize, row: usize) -> Option<(i32, Q)> {
    let a = app();
    let ix = a.ix.as_ref()?;
    match id {
        ID_REC_LIST => Some((4, ix.entries[*a.rec.get(row)? as usize].q)),
        ID_VER_LIST => {
            let n = a.versions.len();
            Some((3, a.versions.get(n.checked_sub(1 + row)?)?.q))
        }
        _ => None,
    }
}

unsafe fn list_slot(id: isize) -> Option<usize> {
    Some(match id {
        ID_REC_LIST => 0,
        ID_FILE_LIST => 1,
        ID_VER_LIST => 2,
        ID_CHAT_LIST => 3,
        ID_REC_PROJ => 4,
        ID_FIND_LIST => 5,
        _ => return None,
    })
}

unsafe fn on_activate(id: isize) {
    let a = app();
    match id {
        ID_REC_LIST => {
            if let Some(&e) = first_selected(a.rec_list).and_then(|r| a.rec.get(r)) {
                jump_to_files(e);
            }
        }
        ID_VER_LIST => {
            let n = a.versions.len();
            let v =
                first_selected(a.ver_list).and_then(|r| n.checked_sub(1 + r)).and_then(|i| a.versions.get(i)).map(|v| (v.session, v.off));
            if let Some((s, off)) = v {
                jump_to_chat(s, Some(off));
            }
        }
        ID_FIND_LIST => on_command(ID_FIND_OPEN, 0, null_mut()),
        _ => {}
    }
}

fn on(ok: bool, id: u32) -> u32 {
    if ok {
        id
    } else {
        id + tray::DISABLED
    }
}

/// Right-click menus. The row under the mouse is already selected when this runs.
unsafe fn context_menu(id: isize) {
    let a = app();
    let Some(ix) = a.ix.clone() else { return };
    let entry_path = |e: u32| ix.entries[e as usize].path.clone();
    let folder_ok = |p: &str| Path::new(p).parent().is_some_and(|d| d.is_dir());
    match id {
        ID_REC_LIST => {
            let rows = all_selected(a.rec_list);
            let Some(&e) = rows.first().and_then(|&r| a.rec.get(r)) else { return };
            let one = rows.len() == 1;
            let p = entry_path(e);
            let items = [
                (1, "Restore to original location", false),
                (2, "Restore to folder...", false),
                (0, "", false),
                (on(one, 3), "Show versions", false),
                (on(one, 4), "Copy path", false),
                (on(one && folder_ok(&p), 5), "Open folder", false),
            ];
            match tray::menu(a.hwnd, &items, false) {
                1 => do_restore(true),
                2 => do_restore(false),
                3 => jump_to_files(e),
                4 => copy_text(&p),
                5 => open_path(&Path::new(&p).parent().unwrap().to_string_lossy()),
                _ => {}
            }
        }
        ID_FILE_LIST => {
            let Some(&e) = first_selected(a.file_list).and_then(|r| a.files.get(r)) else { return };
            let p = entry_path(e);
            let exists = Path::new(&p).exists();
            let items = [
                (1, "Copy path", false),
                (on(exists, 2), "Show in Explorer", false),
                (on(!exists && folder_ok(&p), 3), "Open folder", false),
            ];
            match tray::menu(a.hwnd, &items, false) {
                1 => copy_text(&p),
                2 => reveal(Path::new(&p)),
                3 => open_path(&Path::new(&p).parent().unwrap().to_string_lossy()),
                _ => {}
            }
        }
        ID_VER_LIST => {
            let n = a.versions.len();
            let Some(v) = first_selected(a.ver_list).and_then(|r| n.checked_sub(1 + r)).and_then(|i| a.versions.get(i)) else { return };
            let (si, off, has) = (v.session, v.off, v.text.is_some());
            let items = [
                (1, "Open chat at this version", false),
                (on(has, 2), "Save this version as...", false),
                (on(has, 3), "Copy this version", false),
            ];
            match tray::menu(a.hwnd, &items, false) {
                1 => jump_to_chat(si, Some(off)),
                2 => save_version(),
                3 => {
                    if let Some(t) = a.versions.get(n - 1 - first_selected(a.ver_list).unwrap_or(0)).and_then(|v| v.text.clone()) {
                        copy_text(&t);
                        status("Copied.");
                    }
                }
                _ => {}
            }
        }
        ID_CHAT_LIST => {
            let Some(&si) = first_selected(a.chat_list).and_then(|r| a.chats.get(r)) else { return };
            let s = &ix.sessions[si as usize];
            let can = (agents::get(s.agent).resume)(s).is_some() && !s.sub;
            let items = [
                (on(!s.sub, 6), "Continue in a new chat...", false),
                (on(can, 1), "Resume in a terminal", false),
                (2, "Export as Markdown...", false),
                (0, "", false),
                (3, "Copy log path", false),
                (4, "Show log in Explorer", false),
                (on(Path::new(&s.cwd).is_dir(), 5), "Open project folder", false),
            ];
            let (file, cwd) = (s.file.clone(), s.cwd.clone());
            match tray::menu(a.hwnd, &items, false) {
                6 => continue_chat(),
                1 => resume_chat(),
                2 => export_chat(),
                3 => copy_text(&file),
                4 => reveal(Path::new(&file)),
                5 => open_path(&cwd),
                _ => {}
            }
        }
        ID_FIND_LIST => {
            let Some(h) = first_selected(a.find_list).and_then(|r| a.hits.get(r)) else { return };
            let snip = h.snippet.clone();
            let items = [(1, "Open in Chats", false), (2, "Copy the whole message", false), (3, "Copy the match", false)];
            match tray::menu(a.hwnd, &items, false) {
                1 => on_command(ID_FIND_OPEN, 0, null_mut()),
                2 => copy_hit(),
                3 => copy_text(&snip),
                _ => {}
            }
        }
        _ => {}
    }
}

unsafe fn on_notify(l: LPARAM) -> Option<LRESULT> {
    let a = app();
    let h = &*(l as *const NMHDR);
    let id = h.idFrom as isize;
    match h.code {
        N_TABCHANGE if id == ID_TAB => {
            let c = SendMessageW(a.tab, TCM_GETCURSEL_, 0, 0) as usize;
            show_page(c + 1);
            Some(0)
        }
        N_DISPINFO => {
            let d = &mut *(l as *mut NMLVDISPINFOW);
            if d.item.mask & LVIF_TEXT != 0 {
                let t = disp_text(id, d.item.iItem as usize, d.item.iSubItem);
                put(d.item.pszText, d.item.cchTextMax, &t);
            }
            Some(0)
        }
        N_CHANGED => {
            let n = &*(l as *const NMLISTVIEW);
            if n.uChanged & LVIF_STATE != 0 && (n.uNewState ^ n.uOldState) & LVIS_SELECTED != 0 {
                if let Some(slot) = list_slot(id) {
                    if !a.sel_pending[slot] {
                        a.sel_pending[slot] = true;
                        PostMessageW(a.hwnd, WM_SEL, slot, 0);
                    }
                }
            }
            Some(0)
        }
        N_COLUMN => {
            let n = &*(l as *const NMLISTVIEW);
            let flip = |s: &mut Sort| {
                s.desc = if s.col == n.iSubItem { !s.desc } else { n.iSubItem == 3 && (id == ID_REC_LIST || id == ID_CHAT_LIST) };
                s.col = n.iSubItem;
            };
            match id {
                ID_REC_LIST => {
                    flip(&mut a.rec_sort);
                    fill_rec();
                }
                ID_FILE_LIST => {
                    flip(&mut a.file_sort);
                    refresh_files();
                }
                ID_CHAT_LIST => {
                    flip(&mut a.chat_sort);
                    refresh_chats();
                }
                _ => {}
            }
            Some(0)
        }
        N_DBLCLK | N_RETURN => {
            on_activate(id);
            Some(0)
        }
        N_RCLICK => {
            context_menu(id);
            Some(0)
        }
        N_CUSTOMDRAW if id == ID_REC_LIST || id == ID_VER_LIST => {
            let cd = &mut *(l as *mut NMLVCUSTOMDRAW);
            match cd.nmcd.dwDrawStage {
                CDDS_PREPAINT => Some(CDRF_NOTIFYITEMDRAW as isize),
                CDDS_ITEMPREPAINT => Some(CDRF_NOTIFYSUBITEMDRAW as isize),
                s if s == (CDDS_ITEMPREPAINT | CDDS_SUBITEM) => {
                    let row = cd.nmcd.dwItemSpec;
                    let selected = SendMessageW(h.hwndFrom, LVM_GETITEMSTATE_, row, LVIS_SELECTED as isize) != 0;
                    cd.clrText = match row_q(id, row) {
                        Some((col, q)) if col == cd.iSubItem && !selected => q_color(q),
                        _ if selected => GetSysColor(COLOR_HIGHLIGHTTEXT),
                        _ => GetSysColor(COLOR_WINDOWTEXT),
                    };
                    Some(CDRF_NEWFONT as isize)
                }
                _ => Some(0),
            }
        }
        _ => None,
    }
}

unsafe fn on_selection(slot: usize) {
    let a = app();
    a.sel_pending[slot] = false;
    match slot {
        0 => on_rec_selection(),
        1 => {
            if let Some(&e) = first_selected(a.file_list).and_then(|r| a.files.get(r)) {
                open_file_entry(e);
            }
        }
        2 => show_version(),
        3 => {
            if let Some(&s) = first_selected(a.chat_list).and_then(|r| a.chats.get(r)) {
                open_chat(s);
            }
        }
        4 => {
            // Choosing a project here chooses it for every tab.
            let sel = first_selected(a.rec_proj).and_then(|r| a.projs.get(r)).map(|r| r.id);
            if let Some(id) = sel {
                if id != a.proj_sel {
                    choose_project(id);
                }
            }
        }
        _ => show_hit(),
    }
}

// ---------------------------------------------------------------- window frame

fn caption_buttons(a: &App, cw: i32) -> [RECT; 3] {
    let top = a.s(5);
    let size = a.s(16);
    let mut out = [RECT { left: 0, top: 0, right: 0, bottom: 0 }; 3];
    let mut right = cw - a.s(6);
    for (i, r) in out.iter_mut().enumerate() {
        *r = RECT { left: right - size, top, right, bottom: top + size - a.s(2) };
        right -= size + if i == 0 { a.s(2) } else { 0 };
    }
    out
}

fn inside(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

unsafe fn paint() {
    let a = app();
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(a.hwnd, &mut ps);
    let mut full: RECT = std::mem::zeroed();
    GetClientRect(a.hwnd, &mut full);
    FillRect(dc, &full, a.face);
    if IsZoomed(a.hwnd) == 0 {
        DrawEdge(dc, &mut full, EDGE_RAISED, BF_RECT);
    }
    let (l, t, r, b) = (a.s(3), a.s(3), full.right - a.s(3), a.s(3) + a.s(CAPTION) - a.s(3));
    let active = GetForegroundWindow() == a.hwnd;
    let (c1, c2) =
        if active { ((0x0000, 0x0000, 0x8000), (0x1000, 0x8400, 0xD000)) } else { ((0x8000, 0x8000, 0x8000), (0xC000, 0xC000, 0xC000)) };
    let mut v = [
        TRIVERTEX { x: l, y: t, Red: c1.0, Green: c1.1, Blue: c1.2, Alpha: 0 },
        TRIVERTEX { x: r, y: b, Red: c2.0, Green: c2.1, Blue: c2.2, Alpha: 0 },
    ];
    let mut g = GRADIENT_RECT { UpperLeft: 0, LowerRight: 1 };
    GradientFill(dc, v.as_mut_ptr(), 2, &mut g as *mut _ as *mut _, 1, GRADIENT_FILL_RECT_H);

    DrawIconEx(dc, a.s(6), a.s(4), a.small_icon, a.s(16), a.s(16), 0, null_mut(), DI_NORMAL);
    let old = SelectObject(dc, a.bold);
    SetBkMode(dc, TRANSPARENT as _);
    SetTextColor(dc, if active { 0x00FF_FFFF } else { 0x00E0_E0E0 });
    let title = w("Transcript Toolkit");
    TextOutW(dc, a.s(26), a.s(5), title.as_ptr(), title.len() as i32 - 1);
    SelectObject(dc, old);

    let mut bt = caption_buttons(a, full.right);
    DrawFrameControl(dc, &mut bt[0], DFC_CAPTION, DFCS_CAPTIONCLOSE);
    DrawFrameControl(dc, &mut bt[1], DFC_CAPTION, if IsZoomed(a.hwnd) != 0 { DFCS_CAPTIONRESTORE } else { DFCS_CAPTIONMAX });
    DrawFrameControl(dc, &mut bt[2], DFC_CAPTION, DFCS_CAPTIONMIN);
    EndPaint(a.hwnd, &ps);
}

unsafe fn hit_test(h: HWND, lp: LPARAM) -> LRESULT {
    let a = app();
    let mut pt = POINT { x: lo(lp), y: hi(lp) };
    ScreenToClient(h, &mut pt);
    let mut rc: RECT = std::mem::zeroed();
    GetClientRect(h, &mut rc);
    if IsZoomed(h) == 0 {
        let e = a.s(EDGE);
        let (l, r, t, b) = (pt.x < e, pt.x >= rc.right - e, pt.y < e, pt.y >= rc.bottom - e);
        let code = match (l, r, t, b) {
            (true, _, true, _) => HTTOPLEFT,
            (_, true, true, _) => HTTOPRIGHT,
            (true, _, _, true) => HTBOTTOMLEFT,
            (_, true, _, true) => HTBOTTOMRIGHT,
            (true, _, _, _) => HTLEFT,
            (_, true, _, _) => HTRIGHT,
            (_, _, true, _) => HTTOP,
            (_, _, _, true) => HTBOTTOM,
            _ => 0,
        };
        if code != 0 {
            return code as isize;
        }
    }
    let bt = caption_buttons(a, rc.right);
    if pt.y < a.s(CAPTION) && !bt.iter().any(|r| inside(r, pt.x, pt.y)) {
        HTCAPTION as isize
    } else {
        HTCLIENT as isize
    }
}

unsafe fn on_close() {
    if settings::get().tray_close || settings::get().autostart && app().tray_on {
        hide_to_tray();
    } else {
        save_window();
        DestroyWindow(app().hwnd);
    }
}

unsafe fn tray_menu() {
    let a = app();
    let s = settings::get();
    let items = [
        (MENU_OPEN, "Open Transcript Toolkit", false),
        (MENU_BACKUP, "Update vault now", false),
        (MENU_VAULT, "Vault", s.vault),
        (0, "", false),
        (MENU_QUIT, "Exit", false),
    ];
    match tray::menu(a.hwnd, &items, true) {
        MENU_OPEN => show_window(),
        MENU_BACKUP => {
            if s.vault {
                start_vault(true);
            } else {
                show_window();
                show_page(PAGE_SET);
            }
        }
        MENU_VAULT => set_vault(!s.vault),
        MENU_QUIT => {
            save_window();
            DestroyWindow(a.hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn wndproc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if APP.is_null() {
        return DefWindowProcW(h, m, wp, lp);
    }
    let a = app();
    if m == a.taskbar_created && m != 0 && a.tray_on {
        a.tray_on = false;
        apply_tray();
        return 0;
    }
    match m {
        WM_NCCALCSIZE if wp != 0 => 0,
        // A part of the status bar that opens a page shows a hand.
        WM_SETCURSOR if wp as HWND == a.status && status_target() != 0 => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            1
        }
        WM_NCACTIVATE => {
            InvalidateRect(h, null(), 0);
            1
        }
        WM_GETMINMAXINFO => {
            let mm = &mut *(lp as *mut MINMAXINFO);
            mm.ptMinTrackSize = POINT { x: a.s(MIN_W), y: a.s(MIN_H) };
            let mon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                mm.ptMaxPosition = POINT { x: mi.rcWork.left - mi.rcMonitor.left, y: mi.rcWork.top - mi.rcMonitor.top };
                mm.ptMaxSize = POINT { x: mi.rcWork.right - mi.rcWork.left, y: mi.rcWork.bottom - mi.rcWork.top };
            }
            0
        }
        WM_SIZE => {
            if wp as u32 != SIZE_MINIMIZED {
                layout();
            }
            0
        }
        WM_PAINT => {
            paint();
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => hit_test(h, lp),
        WM_LBUTTONUP => {
            let (x, y) = (lo(lp), hi(lp));
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(h, &mut rc);
            let bt = caption_buttons(a, rc.right);
            if inside(&bt[0], x, y) {
                on_close();
            } else if inside(&bt[1], x, y) {
                ShowWindow(h, if IsZoomed(h) != 0 { SW_RESTORE } else { SW_MAXIMIZE });
            } else if inside(&bt[2], x, y) {
                ShowWindow(h, SW_MINIMIZE);
            }
            0
        }
        WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
            let dc = wp as HDC;
            SetBkColor(dc, GetSysColor(COLOR_BTNFACE));
            if let Some(&(_, c)) = a.colors.iter().find(|c| c.0 == lp as HWND) {
                SetTextColor(dc, c);
            }
            a.face as isize
        }
        WM_COMMAND => {
            on_command((wp & 0xffff) as isize, ((wp >> 16) & 0xffff) as u32, lp as HWND);
            0
        }
        WM_NOTIFY => on_notify(lp).unwrap_or_else(|| DefWindowProcW(h, m, wp, lp)),
        WM_SEL => {
            on_selection(wp);
            0
        }
        WM_TIMER if wp == TIMER_VAULT => {
            start_vault(false);
            0
        }
        WM_TIMER if wp == TIMER_REWRAP => {
            rewrap();
            0
        }
        WM_DROPFILES => {
            let drop = wp as HDROP;
            let n = DragQueryFileW(drop, u32::MAX, null_mut(), 0);
            let mut paths = Vec::new();
            for i in 0..n {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(drop, i, buf.as_mut_ptr(), buf.len() as u32) as usize;
                paths.push(String::from_utf16_lossy(&buf[..len]));
            }
            DragFinish(drop);
            add_roots(paths);
            0
        }
        tray::WM_TRAY => {
            if tray::balloon_clicked(lp) {
                show_window();
                jump_to_kept();
            } else if tray::wants_open(lp) {
                show_window();
            } else if tray::wants_menu(lp) {
                tray_menu();
            }
            0
        }
        WM_UPDATE_DONE => {
            let r = *Box::from_raw(lp as *mut Result<update::Release, String>);
            on_update_done(r, wp == 1);
            0
        }
        WM_SHOW_ME => {
            show_window();
            0
        }
        WM_SCAN_PROGRESS => {
            status(&format!("Scanning transcripts... {} of {}", commas(wp), commas(lp as usize)));
            0
        }
        WM_SCAN_DONE => {
            let ix = *Box::from_raw(lp as *mut Arc<Index>);
            on_scan_done(ix);
            0
        }
        WM_REPLAY_DONE => {
            let v = *Box::from_raw(lp as *mut Vec<Version>);
            if wp == a.gen as usize {
                a.versions = v;
                set_count(a.ver_list, a.versions.len());
                clear_selection(a.ver_list);
                if a.versions.is_empty() {
                    tv::set_doc(a.file_view, Doc::default(), false);
                } else {
                    select_row(a.ver_list, 0);
                }
            }
            0
        }
        WM_PREVIEW_DONE => {
            let (e, v) = *Box::from_raw(lp as *mut (u32, Vec<Version>));
            if wp == a.preview_gen as usize {
                on_preview(e, v);
            }
            0
        }
        WM_CHAT_DONE => {
            let b = *Box::from_raw(lp as *mut Vec<Block>);
            if wp == a.chat_gen as usize {
                a.blocks = b;
                a.blocks_for = a.current_chat;
                render_chat(false);
                if let Some(off) = a.chat_jump.take() {
                    let bi = a.blocks.iter().position(|b| b.off >= off).unwrap_or(0) as u32;
                    if let Some(l) = line_for_block(a.chat_view, bi) {
                        tv::goto(a.chat_view, l, true);
                    }
                }
            }
            0
        }
        WM_FIND_CHAT_DONE => {
            let (si, b) = *Box::from_raw(lp as *mut (u32, Vec<Block>));
            if wp == a.find_gen as usize {
                a.find_blocks = b;
                a.find_session = Some(si);
                if let Some((block, turn)) = a.find_pending.take() {
                    let probe = search::Hit { session: si, block, turn, kind: B::User, ts: 0, flags: 0, snippet: String::new() };
                    render_find(search::locate(&probe, &a.find_blocks).unwrap_or(0));
                }
            }
            0
        }
        WM_SEARCH_DONE => {
            let r = *Box::from_raw(lp as *mut search::Results);
            if wp as u32 == a.search_gen.load(Ordering::SeqCst) {
                on_search_done(r);
            }
            0
        }
        WM_VAULT_DONE => {
            let r = *Box::from_raw(lp as *mut vault::Report);
            on_vault_done(r, wp == 1);
            0
        }
        WM_RESTORE_DONE => {
            let (report, first) = *Box::from_raw(lp as *mut (String, Option<PathBuf>));
            a.busy_restore = false;
            set_status();
            let flags = if first.is_some() { MB_YESNO } else { MB_OK };
            if msg(&report, flags | MB_ICONINFORMATION) == IDYES {
                if let Some(p) = &first {
                    reveal(p);
                }
            }
            if wp == 1 {
                // Files went back to their real paths, so their disk state changed.
                start_scan();
            }
            0
        }
        WM_CLOSE => {
            on_close();
            0
        }
        WM_DESTROY => {
            if a.tray_on {
                tray::remove(h);
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

unsafe fn jump_to_kept() {
    let a = app();
    show_page(PAGE_CHAT);
    set_text(a.chat_filter, "kept");
    let s = &mut a.chat_sort;
    s.col = 3;
    s.desc = true;
    refresh_chats();
}

/// Global shortcuts. Returns true when the key was handled.
unsafe fn accelerator(m: &MSG) -> bool {
    let a = app();
    let alt = m.message == WM_SYSKEYDOWN;
    if m.message != WM_KEYDOWN && !alt {
        return false;
    }
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    let shift = GetKeyState(VK_SHIFT as i32) < 0;
    let key = m.wParam as u16;
    if a.page == PAGE_INTRO {
        return false;
    }
    let focus = GetFocus();
    if alt && a.page == PAGE_CHAT && (key == VK_UP || key == VK_DOWN) {
        jump_prompt(key == VK_DOWN);
        return true;
    }
    if alt {
        return false;
    }
    let (find_box, view) = match a.page {
        PAGE_FILE => (a.file_find, a.file_view),
        PAGE_CHAT => (a.chat_find, a.chat_view),
        _ => (null_mut(), null_mut()),
    };
    if ctrl && (b'1'..=b'5').contains(&(key as u8)) && key < 256 {
        show_page((key as u8 - b'0') as usize);
        return true;
    }
    if key == VK_F5 {
        start_scan();
        return true;
    }
    if ctrl && shift && key == b'F' as u16 {
        show_page(PAGE_FIND);
        SendMessageW(a.find_q, EM_SETSEL, 0, -1);
        return true;
    }
    if ctrl && (key == b'F' as u16 || key == b'L' as u16) {
        let target = match (a.page, key == b'L' as u16) {
            (PAGE_FIND, _) => a.find_q,
            (PAGE_REC, _) => a.rec_filter,
            (PAGE_FILE, true) => a.file_filter,
            (PAGE_CHAT, true) => a.chat_filter,
            (PAGE_SET, _) => return false,
            _ => find_box,
        };
        SetFocus(target);
        SendMessageW(target, EM_SETSEL, 0, -1);
        return true;
    }
    if key == VK_RETURN && focus == a.find_q {
        run_search();
        return true;
    }
    if key == VK_RETURN && (focus == a.rec_list || focus == a.ver_list || focus == a.find_list) {
        let id = GetDlgCtrlID(focus) as isize;
        on_activate(id);
        return true;
    }
    if !view.is_null() && (key == VK_F3 || (key == VK_RETURN && focus == find_box)) {
        let needle = text_of(find_box);
        tv::set_marks(view, std::slice::from_ref(&needle));
        if !tv::find(view, &needle, !shift) && !needle.is_empty() {
            status("Not found");
        }
        return true;
    }
    if ctrl && key == b'S' as u16 {
        match a.page {
            PAGE_FILE => save_version(),
            PAGE_CHAT => export_chat(),
            _ => return false,
        }
        return true;
    }
    if ctrl && key == b'A' as u16 {
        let mut class = [0u16; 32];
        GetClassNameW(focus, class.as_mut_ptr(), 32);
        let name = String::from_utf16_lossy(&class[..class.iter().position(|&c| c == 0).unwrap_or(0)]);
        if name.eq_ignore_ascii_case("edit") {
            SendMessageW(focus, EM_SETSEL, 0, -1);
            return true;
        }
        if focus == a.rec_list {
            let mut it: LVITEMW = std::mem::zeroed();
            it.stateMask = LVIS_SELECTED;
            it.state = LVIS_SELECTED;
            SendMessageW(a.rec_list, LVM_SETITEMSTATE_, usize::MAX, &it as *const _ as isize);
            return true;
        }
    }
    false
}

pub unsafe fn run() {
    let tray_start = std::env::args().any(|x| x == "--tray");
    let class = w("TranscriptToolkit");
    // One copy at a time: a second launch just brings the running one forward.
    CreateMutexW(null(), 0, w("TranscriptToolkit.single").as_ptr());
    if GetLastError() == ERROR_ALREADY_EXISTS {
        let other = FindWindowW(class.as_ptr(), null());
        if !other.is_null() && !tray_start {
            PostMessageW(other, WM_SHOW_ME, 0, 0);
        }
        return;
    }
    SetProcessDPIAware();
    CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
    let icc =
        INITCOMMONCONTROLSEX { dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES | ICC_TAB_CLASSES };
    InitCommonControlsEx(&icc);
    tv::register();

    let inst = GetModuleHandleW(null());
    let icon = LoadIconW(inst, 1 as *const u16);
    let small_icon =
        LoadImageW(inst, 1 as *const u16, IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), 0) as HICON;
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(wndproc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: inst,
        hIcon: icon,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hbrBackground: null_mut(),
        lpszMenuName: null(),
        lpszClassName: class.as_ptr(),
    };
    RegisterClassW(&wc);

    let dc = GetDC(null_mut());
    let dpi = GetDeviceCaps(dc, LOGPIXELSX as i32);
    ReleaseDC(null_mut(), dc);
    let st = settings::get();
    let (sw, sh) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let (ww, wh) = (W * dpi / 96, H * dpi / 96);
    let (mut x, mut y, mut cw, mut ch) = ((sw - ww) / 2, (sh - wh) / 2, ww, wh);
    if let Some((sx, sy, sw2, sh2)) = st.win {
        let vis = sx + 100 < GetSystemMetrics(SM_CXVIRTUALSCREEN) + GetSystemMetrics(SM_XVIRTUALSCREEN)
            && sy >= GetSystemMetrics(SM_YVIRTUALSCREEN) - 10
            && sx + sw2 > 100;
        if vis {
            (x, y, cw, ch) = (sx, sy, sw2.max(MIN_W * dpi / 96), sh2.max(MIN_H * dpi / 96));
        }
    }
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW | WS_EX_ACCEPTFILES,
        class.as_ptr(),
        w("Transcript Toolkit").as_ptr(),
        WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU | WS_CLIPCHILDREN,
        x,
        y,
        cw,
        ch,
        null_mut(),
        null_mut(),
        inst,
        null(),
    );

    let tahoma = "Tahoma";
    let mut a = Box::<App>::default();
    a.hwnd = hwnd;
    a.dpi = dpi;
    a.font = make_font(tahoma, 8, dpi, 400);
    a.bold = make_font(tahoma, 8, dpi, 700);
    a.big = make_font(tahoma, 12, dpi, 700);
    a.mono = make_font("Consolas", 9, dpi, 400);
    a.face = GetSysColorBrush(COLOR_BTNFACE);
    a.icon = icon;
    a.small_icon = if small_icon.is_null() { icon } else { small_icon };
    a.page = PAGE_CHAT;
    a.rec_sort = Sort { col: 9, desc: false };
    a.file_sort = Sort { col: 0, desc: true };
    a.chat_sort = Sort { col: 3, desc: true };
    a.search_gen = Arc::new(AtomicU32::new(0));
    a.redactor = Some(Redactor::new());
    a.taskbar_created = RegisterWindowMessageW(w("TaskbarCreated").as_ptr());
    APP = Box::into_raw(a);
    let a = app();
    // The window measured its frame while it was being created, before the app could answer; measure it again
    // now, so the client area is the whole window from the first paint.
    SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    build(a);
    set_check(a.chat_redact, st.redact);
    set_check(a.rec_noise, st.noise);
    EnableWindow(a.rec_open, 0);
    EnableWindow(a.rec_restore, 0);
    EnableWindow(a.rec_putback, 0);

    // Keep the startup entry pointing at this exe if it was moved.
    if st.autostart && !tray::autostart_points_here() {
        tray::set_autostart(true);
    }
    apply_tray();
    apply_timer();
    if st.vault {
        start_vault(false);
    }
    if tray_start && a.tray_on {
        show_page(if !st.intro_seen { PAGE_INTRO } else { st.tab.clamp(PAGE_CHAT, PAGE_SET) });
    } else {
        ShowWindow(hwnd, if st.maximized { SW_SHOWMAXIMIZED } else { SW_SHOW });
        let page = if !st.intro_seen { PAGE_INTRO } else { st.tab.clamp(PAGE_CHAT, PAGE_SET) };
        show_page(page);
        UpdateWindow(hwnd);
        start_scan();
    }

    let mut m: MSG = std::mem::zeroed();
    while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
        if accelerator(&m) {
            continue;
        }
        if IsDialogMessageW(hwnd, &m) != 0 {
            continue;
        }
        TranslateMessage(&m);
        DispatchMessageW(&m);
    }
}

#[cfg(test)]
mod tests {
    use super::{hanging, part_at};

    #[test]
    fn days_and_their_dates() {
        use super::{day_at, day_of, weekday, Grid};
        // 2026-11-16 is a Monday.
        let monday = day_of("2026-11-16").unwrap();
        assert_eq!(weekday(monday), 0);
        assert_eq!(weekday(monday + 6), 6);
        assert_eq!(day_of(" 2026-02-28 "), Some(monday - 261));
        assert_eq!(day_of("2026-02-30"), None);
        assert_eq!(day_of("2026-11"), None);
        let g = Grid { first: monday - 14, today: monday + 2, weeks: 3, cell: 7, step: 9 };
        assert_eq!(day_at(&g, 0, 0), Some(monday - 14));
        assert_eq!(day_at(&g, 7, 0), None, "the gap between cells");
        assert_eq!(day_at(&g, 18, 9), Some(monday + 1));
        assert_eq!(day_at(&g, 18, 27), None, "a day still to come");
        assert_eq!(day_at(&g, 27, 0), None, "past the last week");
    }

    #[test]
    fn a_click_falls_in_the_part_it_is_over() {
        let widths = [40, 50, 30];
        assert_eq!(
            [0, 39, 40, 89, 90, 119, 120].map(|x| part_at(&widths, x)),
            [Some(0), Some(0), Some(1), Some(1), Some(2), Some(2), None]
        );
    }

    #[test]
    fn a_row_wraps_under_its_own_text() {
        let lines = hanging("At risk", "one two three four five six seven eight nine ten eleven twelve", 40);
        assert_eq!(lines[0], "At risk   one two three four five six");
        assert!(lines[1..].iter().all(|l| l.starts_with("          ") && l.len() <= 40), "{lines:?}");
        assert_eq!(hanging("Vault", "off", 40), vec!["Vault     off".to_string()]);
        // A list breaks between its items, not inside a name.
        let list = hanging("Found", "3 chats, 9 KB    Claude Code 1, VS Code Copilot Chat 1, Pi 1", 50);
        assert_eq!(list, ["Found     3 chats, 9 KB    Claude Code 1,", "          VS Code Copilot Chat 1, Pi 1"]);
    }
}
