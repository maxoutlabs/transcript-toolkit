//! A virtualized read-only text pane. It only ever draws visible lines, so huge files stay instant.

use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::UI::Controls::SetScrollInfo;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const C_NORM: u8 = 0;
pub const C_DIM: u8 = 1;
pub const C_ADD: u8 = 2;
pub const C_DEL: u8 = 3;
pub const C_HUNK: u8 = 4;
pub const C_USER: u8 = 5;
pub const C_AGENT: u8 = 6;
pub const C_TOOL: u8 = 7;
pub const C_COMPACT: u8 = 8;
pub const C_THINK: u8 = 9;
/// Lines inside a code fence in a prompt or a reply.
pub const C_CODE: u8 = 10;
const CONT: u8 = 0x80;

const CF_TEXT_W: u32 = 13;
/// Notification code sent in WM_COMMAND when a line is double-clicked.
pub const DBLCLK: usize = 1;

const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    r | (g << 8) | (b << 16)
}

fn color(c: u8) -> u32 {
    match c & 0x7f {
        C_DIM => rgb(128, 128, 128),
        C_ADD => rgb(85, 255, 85),
        C_DEL => rgb(255, 85, 85),
        C_HUNK => rgb(85, 255, 255),
        C_USER => rgb(255, 255, 85),
        C_AGENT => rgb(255, 255, 255),
        C_TOOL => rgb(85, 255, 255),
        C_COMPACT => rgb(255, 85, 255),
        C_THINK => rgb(128, 128, 128),
        C_CODE => rgb(85, 255, 85),
        _ => rgb(192, 192, 192),
    }
}

#[derive(Default)]
pub struct Doc {
    buf: Vec<u16>,
    lines: Vec<(u32, u32, u8)>,
    tags: Vec<u32>,
    max: usize,
    pub gutter: bool,
    /// Applied to every line pushed from now on, so a caller can map lines back to its own items.
    pub tag: u32,
}

impl Doc {
    /// Appends text, splitting on newlines and optionally wrapping at `wrap` columns.
    pub fn push(&mut self, text: &str, c: u8, wrap: Option<usize>) {
        for raw in text.split('\n') {
            let units = expand(raw);
            match wrap {
                Some(w) if units.len() > w => {
                    let mut p = 0;
                    let mut first = true;
                    while p < units.len() {
                        let mut e = (p + w).min(units.len());
                        if e < units.len() {
                            if let Some(sp) = units[p..e].iter().rposition(|&u| u == 32) {
                                if sp > w / 2 {
                                    e = p + sp + 1;
                                }
                            }
                        }
                        self.add(&units[p..e], if first { c } else { c | CONT });
                        first = false;
                        p = e;
                    }
                }
                _ => self.add(&units, c),
            }
        }
    }

    fn add(&mut self, u: &[u16], c: u8) {
        let at = self.buf.len() as u32;
        self.buf.extend_from_slice(u);
        self.lines.push((at, u.len() as u32, c));
        self.tags.push(self.tag);
        self.max = self.max.max(u.len());
    }

    fn line(&self, i: usize) -> &[u16] {
        let (s, n, _) = self.lines[i];
        &self.buf[s as usize..(s + n) as usize]
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn as_text(&self, a: usize, b: usize) -> Vec<u16> {
        let mut o = Vec::new();
        for i in a..=b.min(self.lines.len().saturating_sub(1)) {
            if i > a && self.lines[i].2 & CONT == 0 {
                o.extend_from_slice(&[13, 10]);
            }
            o.extend_from_slice(self.line(i));
        }
        o
    }
}

fn expand(s: &str) -> Vec<u16> {
    let mut v = Vec::with_capacity(s.len());
    for u in s.encode_utf16() {
        match u {
            9 => v.extend_from_slice(&[32, 32, 32, 32]),
            13 => {}
            x if x < 32 => {}
            x => v.push(x),
        }
    }
    v
}

struct View {
    doc: Doc,
    marks: Vec<Vec<u16>>,
    /// Where prompts, compactions and search matches are, as (line, kind), for the strip beside the
    /// scrollbar. Worked out when the text or the search terms change, not at every paint.
    ticks: Vec<(u32, u8)>,
    top: usize,
    left: usize,
    sel: Option<(usize, usize)>,
    drag: bool,
    font: HFONT,
    ch: i32,
    cw: i32,
    w: i32,
    h: i32,
    /// Scrollbars only when the text does not fit.
    fitted: bool,
}

const fn wide(s: &[u8; 7]) -> [u16; 7] {
    let mut o = [0u16; 7];
    let mut i = 0;
    while i < 7 {
        o[i] = s[i] as u16;
        i += 1;
    }
    o
}
static CLASS: [u16; 7] = wide(b"TTView\0");

pub unsafe fn register() {
    let wc = WNDCLASSW {
        style: CS_DBLCLKS,
        lpfnWndProc: Some(proc_),
        hInstance: GetModuleHandleW(null()),
        hCursor: LoadCursorW(null_mut(), IDC_IBEAM),
        lpszClassName: CLASS.as_ptr(),
        hbrBackground: null_mut(),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hIcon: null_mut(),
        lpszMenuName: null(),
    };
    RegisterClassW(&wc);
}

pub unsafe fn create(parent: HWND, id: isize, x: i32, y: i32, w: i32, h: i32, font: HFONT) -> HWND {
    make(parent, id, x, y, w, h, font, false)
}

/// A view whose scrollbars appear only when the text does not fit, for a short fixed text.
pub unsafe fn create_fitted(parent: HWND, id: isize, font: HFONT) -> HWND {
    make(parent, id, 0, 0, 0, 0, font, true)
}

#[allow(clippy::too_many_arguments)]
unsafe fn make(parent: HWND, id: isize, x: i32, y: i32, w: i32, h: i32, font: HFONT, fitted: bool) -> HWND {
    let scroll = if fitted { 0 } else { WS_VSCROLL | WS_HSCROLL };
    let hwnd = CreateWindowExW(
        WS_EX_CLIENTEDGE,
        CLASS.as_ptr(),
        null(),
        WS_CHILD | scroll | WS_TABSTOP,
        x,
        y,
        w,
        h,
        parent,
        id as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    let dc = GetDC(hwnd);
    let old = SelectObject(dc, font);
    let mut tm: TEXTMETRICW = std::mem::zeroed();
    GetTextMetricsW(dc, &mut tm);
    SelectObject(dc, old);
    ReleaseDC(hwnd, dc);
    let v = Box::new(View {
        doc: Doc::default(),
        marks: Vec::new(),
        ticks: Vec::new(),
        top: 0,
        left: 0,
        sel: None,
        drag: false,
        font,
        ch: tm.tmHeight,
        cw: tm.tmAveCharWidth,
        w: 0,
        h: 0,
        fitted,
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(v) as isize);
    let mut rc = std::mem::zeroed();
    GetClientRect(hwnd, &mut rc);
    let v = view(hwnd).unwrap();
    v.w = rc.right;
    v.h = rc.bottom;
    bars(hwnd, v);
    hwnd
}

unsafe fn view<'a>(h: HWND) -> Option<&'a mut View> {
    (GetWindowLongPtrW(h, GWLP_USERDATA) as *mut View).as_mut()
}

/// Number of whole columns that fit, for wrapping chat text.
pub unsafe fn columns(h: HWND) -> usize {
    view(h).map(|v| ((v.w - 8) / v.cw.max(1)).max(20) as usize).unwrap_or(80)
}

pub unsafe fn set_doc(h: HWND, doc: Doc, keep_scroll: bool) {
    if let Some(v) = view(h) {
        v.doc = doc;
        v.ticks = ticks(&v.doc, &v.marks);
        if !keep_scroll {
            v.top = 0;
            v.left = 0;
        }
        v.sel = None;
        clamp(v);
        bars(h, v);
        InvalidateRect(h, null(), 0);
    }
}

/// Highlights every occurrence of these terms (case-insensitive).
pub unsafe fn set_marks(h: HWND, terms: &[String]) {
    if let Some(v) = view(h) {
        v.marks = terms.iter().filter(|t| !t.is_empty()).map(|t| t.to_lowercase().encode_utf16().collect()).collect();
        v.ticks = ticks(&v.doc, &v.marks);
        InvalidateRect(h, null(), 0);
    }
}

/// Scrolls so `line` sits near the top third and selects it.
pub unsafe fn goto(h: HWND, line: usize, select: bool) {
    if let Some(v) = view(h) {
        if v.doc.is_empty() {
            return;
        }
        let line = line.min(v.doc.lines.len() - 1);
        if select {
            v.sel = Some((line, line));
        }
        let vis = visible(v);
        v.top = line.saturating_sub(vis / 4);
        clamp(v);
        bars(h, v);
        InvalidateRect(h, null(), 0);
    }
}

/// Scrolls so `line` is the first visible line.
pub unsafe fn set_top(h: HWND, line: usize) {
    if let Some(v) = view(h) {
        v.top = line;
        clamp(v);
        bars(h, v);
        InvalidateRect(h, null(), 0);
    }
}

/// The selected line, or else the first visible one.
pub unsafe fn current(h: HWND) -> usize {
    view(h).map(|v| v.sel.map(|s| s.1).unwrap_or(v.top)).unwrap_or(0)
}

pub unsafe fn top(h: HWND) -> usize {
    view(h).map(|v| v.top).unwrap_or(0)
}

pub unsafe fn tag_at(h: HWND, line: usize) -> Option<u32> {
    view(h).and_then(|v| v.doc.tags.get(line).copied())
}

pub unsafe fn line_of_tag(h: HWND, tag: u32) -> Option<usize> {
    view(h).and_then(|v| v.doc.tags.iter().position(|&t| t == tag))
}

pub unsafe fn line_text(h: HWND, line: usize) -> String {
    view(h).filter(|v| line < v.doc.lines.len()).map(|v| String::from_utf16_lossy(v.doc.line(line))).unwrap_or_default()
}

pub unsafe fn copy(h: HWND) {
    if let Some(v) = view(h) {
        if v.doc.is_empty() {
            return;
        }
        let (a, b) = v.sel.map(|(x, y)| (x.min(y), x.max(y))).unwrap_or((0, v.doc.lines.len() - 1));
        set_clipboard(h, &v.doc.as_text(a, b));
    }
}

pub unsafe fn set_clipboard(h: HWND, t: &[u16]) {
    if OpenClipboard(h) == 0 {
        return;
    }
    EmptyClipboard();
    let m = GlobalAlloc(GMEM_MOVEABLE, (t.len() + 1) * 2);
    if !m.is_null() {
        let p = GlobalLock(m) as *mut u16;
        if !p.is_null() {
            std::ptr::copy_nonoverlapping(t.as_ptr(), p, t.len());
            *p.add(t.len()) = 0;
            GlobalUnlock(m);
            SetClipboardData(CF_TEXT_W, m as HANDLE);
        }
    }
    CloseClipboard();
}

/// Finds the next line containing `needle` (case-insensitive) and selects it.
pub unsafe fn find(h: HWND, needle: &str, forward: bool) -> bool {
    let Some(v) = view(h) else { return false };
    let n: Vec<u16> = needle.to_lowercase().encode_utf16().collect();
    let count = v.doc.lines.len();
    if n.is_empty() || count == 0 {
        return false;
    }
    let lower = lower16;
    let start = v.sel.map(|s| s.1).unwrap_or(if forward { count - 1 } else { 0 });
    for step in 1..=count {
        let i = if forward { (start + step) % count } else { (start + count * 2 - step) % count };
        let l = v.doc.line(i);
        if l.len() >= n.len() && l.windows(n.len()).any(|w| w.iter().zip(&n).all(|(a, b)| lower(*a) == *b)) {
            v.sel = Some((i, i));
            let vis = visible(v);
            if i < v.top || i >= v.top + vis {
                v.top = i.saturating_sub(vis / 3);
            }
            clamp(v);
            bars(h, v);
            InvalidateRect(h, null(), 0);
            return true;
        }
    }
    false
}

fn visible(v: &View) -> usize {
    (v.h / v.ch.max(1)).max(1) as usize
}

fn gutter(v: &View) -> i32 {
    if v.doc.gutter {
        v.cw * 7
    } else {
        4
    }
}

fn cols(v: &View) -> usize {
    (((v.w - gutter(v) - strip(v)) / v.cw.max(1)).max(1)) as usize
}

/// The width of the strip of ticks at the right edge. A view that scrolls always keeps it, so text wraps
/// the same whether or not there is anything to mark.
fn strip(v: &View) -> i32 {
    if v.fitted {
        0
    } else {
        v.cw.max(6)
    }
}

const TICK_PROMPT: u8 = 0;
const TICK_COMPACT: u8 = 1;
const TICK_MATCH: u8 = 2;

/// Lines worth a tick: the start of each prompt and compaction, and each line holding a search term. At
/// most about two thousand of each, which is more than the strip has pixels.
fn ticks(doc: &Doc, marks: &[Vec<u16>]) -> Vec<(u32, u8)> {
    let n = doc.lines.len();
    let bucket = (n / 2000).max(1);
    let mut last = [usize::MAX; 3];
    let mut out = Vec::new();
    for i in 0..n {
        let c = doc.lines[i].2;
        let first = c & CONT == 0;
        let mut add = |kind: u8| {
            if last[kind as usize] != i / bucket {
                last[kind as usize] = i / bucket;
                out.push((i as u32, kind));
            }
        };
        match c & 0x7f {
            C_USER if first => add(TICK_PROMPT),
            C_COMPACT if first => add(TICK_COMPACT),
            _ => {}
        }
        if !marks.is_empty() {
            let low: Vec<u16> = doc.line(i).iter().map(|&u| lower16(u)).collect();
            if marks.iter().any(|m| !m.is_empty() && low.windows(m.len()).any(|w| w == &m[..])) {
                add(TICK_MATCH);
            }
        }
    }
    out
}

/// The line a point in the strip stands for.
fn strip_line(v: &View, y: i32) -> usize {
    let n = v.doc.lines.len();
    ((y.max(0) as i64 * n as i64 / v.h.max(1) as i64) as usize).min(n.saturating_sub(1))
}

fn clamp(v: &mut View) {
    v.top = v.top.min(v.doc.lines.len().saturating_sub(visible(v)));
    v.left = v.left.min(v.doc.max.saturating_sub(cols(v)));
}

unsafe fn bars(h: HWND, v: &View) {
    let mut si = SCROLLINFO {
        cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
        // Shown always, greyed when there is nothing to scroll, except in a fitted view.
        fMask: SIF_ALL | if v.fitted { 0 } else { SIF_DISABLENOSCROLL },
        nMin: 0,
        nMax: v.doc.lines.len() as i32 - 1,
        nPage: visible(v) as u32,
        nPos: v.top as i32,
        nTrackPos: 0,
    };
    SetScrollInfo(h, SB_VERT, &si, 1);
    si.nMax = v.doc.max as i32;
    si.nPage = cols(v) as u32;
    si.nPos = v.left as i32;
    SetScrollInfo(h, SB_HORZ, &si, 1);
}

unsafe fn scroll_to(h: HWND, v: &mut View, top: isize, left: isize) {
    v.top = top.max(0) as usize;
    v.left = left.max(0) as usize;
    clamp(v);
    bars(h, v);
    InvalidateRect(h, null(), 0);
}

unsafe fn paint(h: HWND, v: &View) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, v.w, v.h);
    let old_bmp = SelectObject(mem, bmp);
    let old_font = SelectObject(mem, v.font);
    let rc = RECT { left: 0, top: 0, right: v.w, bottom: v.h };
    let bg = CreateSolidBrush(0);
    FillRect(mem, &rc, bg);
    DeleteObject(bg);
    let sel_brush = CreateSolidBrush(rgb(0, 0, 128));
    let mark_brush = CreateSolidBrush(rgb(128, 96, 0));
    SetBkMode(mem, TRANSPARENT as _);
    let sel = v.sel.map(|(a, b)| (a.min(b), a.max(b)));
    let g = gutter(v);
    let c = cols(v) + 2;
    let mut n = v.top;
    let mut y = 0;
    while n < v.doc.lines.len() && y < v.h {
        if sel.is_some_and(|(a, b)| n >= a && n <= b) {
            let r = RECT { left: 0, top: y, right: v.w, bottom: y + v.ch };
            FillRect(mem, &r, sel_brush);
        }
        if v.doc.gutter {
            SetTextColor(mem, rgb(96, 96, 96));
            let num: Vec<u16> = format!("{:>6}", n + 1).encode_utf16().collect();
            TextOutW(mem, 0, y, num.as_ptr(), num.len() as i32);
        }
        let l = v.doc.line(n);
        if !v.marks.is_empty() && l.len() > v.left {
            let shown = &l[v.left..l.len().min(v.left + c)];
            let low: Vec<u16> = shown.iter().map(|&u| lower16(u)).collect();
            for m in &v.marks {
                if m.len() > low.len() {
                    continue;
                }
                let mut i = 0;
                while i + m.len() <= low.len() {
                    if low[i..i + m.len()] == m[..] {
                        let x = g + i as i32 * v.cw;
                        let r = RECT { left: x, top: y, right: x + m.len() as i32 * v.cw, bottom: y + v.ch };
                        FillRect(mem, &r, mark_brush);
                        i += m.len();
                    } else {
                        i += 1;
                    }
                }
            }
        }
        if l.len() > v.left {
            let part = &l[v.left..l.len().min(v.left + c)];
            SetTextColor(mem, color(v.doc.lines[n].2));
            TextOutW(mem, g, y, part.as_ptr(), part.len() as i32);
        }
        n += 1;
        y += v.ch;
    }
    DeleteObject(sel_brush);
    DeleteObject(mark_brush);
    let sw = strip(v);
    if sw > 0 && !v.doc.is_empty() {
        let x = v.w - sw;
        let back = CreateSolidBrush(rgb(40, 40, 40));
        FillRect(mem, &RECT { left: x, top: 0, right: v.w, bottom: v.h }, back);
        DeleteObject(back);
        let n = v.doc.lines.len() as i64;
        // One brush per kind, not one per tick: a long chat has thousands of ticks and this runs at every scroll.
        let brushes = [CreateSolidBrush(color(C_USER)), CreateSolidBrush(color(C_COMPACT)), CreateSolidBrush(rgb(255, 85, 85))];
        for &(line, kind) in &v.ticks {
            let y = ((line as i64 * v.h as i64) / n.max(1)) as i32;
            // Matches take the right half, so a match on a prompt still shows.
            let left = if kind == TICK_MATCH { x + sw / 2 } else { x + 1 };
            let b = brushes[(kind as usize).min(2)];
            FillRect(mem, &RECT { left, top: y.min(v.h - 2), right: v.w - 1, bottom: y.min(v.h - 2) + 2 }, b);
        }
        for b in brushes {
            DeleteObject(b);
        }
    }
    BitBlt(dc, 0, 0, v.w, v.h, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old_font);
    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(h, &ps);
}

fn lower16(u: u16) -> u16 {
    if (65..=90).contains(&u) {
        u + 32
    } else {
        char::from_u32(u as u32).and_then(|c| c.to_lowercase().next()).filter(|c| (*c as u32) < 0x10000).map(|c| c as u16).unwrap_or(u)
    }
}

fn line_at(v: &View, y: i32) -> usize {
    let n = v.top as isize + (y.max(0) / v.ch.max(1)) as isize;
    (n.max(0) as usize).min(v.doc.lines.len().saturating_sub(1))
}

unsafe extern "system" fn proc_(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(v) = view(h) else { return DefWindowProcW(h, m, w, l) };
    let page = visible(v) as isize;
    match m {
        WM_ERASEBKGND => 1,
        WM_GETDLGCODE => (DLGC_WANTARROWS | DLGC_WANTCHARS) as LRESULT,
        WM_SIZE => {
            v.w = (l & 0xffff) as i32;
            v.h = ((l >> 16) & 0xffff) as i32;
            clamp(v);
            bars(h, v);
            InvalidateRect(h, null(), 0);
            0
        }
        WM_PAINT => {
            paint(h, v);
            0
        }
        WM_VSCROLL | WM_HSCROLL => {
            let vert = m == WM_VSCROLL;
            let (bar, pos, step, pg) =
                if vert { (SB_VERT, v.top as isize, 1, page) } else { (SB_HORZ, v.left as isize, 4, cols(v) as isize) };
            let code = (w & 0xffff) as i32;
            let next = match code {
                c if c == SB_LINEUP => pos - step,
                c if c == SB_LINEDOWN => pos + step,
                c if c == SB_PAGEUP => pos - pg,
                c if c == SB_PAGEDOWN => pos + pg,
                c if c == SB_THUMBTRACK || c == SB_THUMBPOSITION => {
                    let mut si: SCROLLINFO = std::mem::zeroed();
                    si.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
                    si.fMask = SIF_TRACKPOS;
                    GetScrollInfo(h, bar, &mut si);
                    si.nTrackPos as isize
                }
                _ => pos,
            };
            if vert {
                scroll_to(h, v, next, v.left as isize);
            } else {
                scroll_to(h, v, v.top as isize, next);
            }
            0
        }
        WM_MOUSEWHEEL => {
            let d = ((w >> 16) & 0xffff) as u16 as i16 as isize;
            scroll_to(h, v, v.top as isize - d / 40, v.left as isize);
            0
        }
        WM_LBUTTONDOWN => {
            SetFocus(h);
            let (x, y) = ((l & 0xffff) as i16 as i32, ((l >> 16) & 0xffff) as i16 as i32);
            if strip(v) > 0 && x >= v.w - strip(v) && !v.doc.is_empty() {
                let line = strip_line(v, y);
                v.top = line.saturating_sub(visible(v) / 4);
                clamp(v);
                bars(h, v);
                InvalidateRect(h, null(), 0);
                return 0;
            }
            if !v.doc.is_empty() {
                let n = line_at(v, ((l >> 16) & 0xffff) as i16 as i32);
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                v.sel = Some(match (shift, v.sel) {
                    (true, Some((a, _))) => (a, n),
                    _ => (n, n),
                });
                v.drag = true;
                SetCapture(h);
                InvalidateRect(h, null(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            if v.drag {
                let y = ((l >> 16) & 0xffff) as i16 as i32;
                if y < 0 {
                    v.top = v.top.saturating_sub(1);
                } else if y > v.h {
                    v.top += 1;
                }
                clamp(v);
                let n = line_at(v, y.min(v.h - 1));
                if let Some(s) = &mut v.sel {
                    s.1 = n;
                }
                bars(h, v);
                InvalidateRect(h, null(), 0);
            }
            0
        }
        WM_LBUTTONDBLCLK => {
            v.drag = false;
            // Two quick clicks on the strip are two jumps, not a request to open what is under the text.
            let x = (l & 0xffff) as i16 as i32;
            if strip(v) > 0 && x >= v.w - strip(v) {
                return 0;
            }
            let id = GetDlgCtrlID(h) as usize;
            SendMessageW(GetParent(h), WM_COMMAND, id | (DBLCLK << 16), h as isize);
            0
        }
        WM_LBUTTONUP => {
            v.drag = false;
            ReleaseCapture();
            0
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let (t, x) = (v.top as isize, v.left as isize);
            match w as u16 {
                VK_UP => scroll_to(h, v, t - 1, x),
                VK_DOWN => scroll_to(h, v, t + 1, x),
                VK_PRIOR => scroll_to(h, v, t - page, x),
                VK_NEXT => scroll_to(h, v, t + page, x),
                VK_HOME => scroll_to(h, v, if ctrl { 0 } else { t }, 0),
                VK_END => scroll_to(h, v, if ctrl { isize::MAX / 2 } else { t }, x),
                VK_LEFT => scroll_to(h, v, t, x - 4),
                VK_RIGHT => scroll_to(h, v, t, x + 4),
                k if ctrl && k == b'C' as u16 => copy(h),
                k if ctrl && k == b'A' as u16 && !v.doc.is_empty() => {
                    v.sel = Some((0, v.doc.lines.len() - 1));
                    InvalidateRect(h, null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_NCDESTROY => {
            drop(Box::from_raw(v as *mut View));
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            DefWindowProcW(h, m, w, l)
        }
        _ => DefWindowProcW(h, m, w, l),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompts_compactions_and_matches_get_ticks() {
        let mut d = Doc::default();
        d.push("── You ──", C_USER, None);
        d.push("a prompt long enough to wrap onto a second line", C_USER, Some(20));
        d.push("a reply about the Separator", C_AGENT, None);
        d.push("Compacted.", C_COMPACT, None);
        d.push("another reply", C_AGENT, None);
        let marks = vec!["separator".encode_utf16().collect::<Vec<u16>>()];
        let t = ticks(&d, &marks);
        // The header and the prompt's first line, not the lines it wrapped onto.
        let prompts: Vec<u32> = t.iter().filter(|x| x.1 == TICK_PROMPT).map(|x| x.0).collect();
        assert_eq!(prompts, [0, 1]);
        let wrapped = d.len() as u32 - 3;
        assert_eq!(t.iter().find(|x| x.1 == TICK_MATCH).map(|x| x.0), Some(wrapped));
        assert_eq!(t.iter().find(|x| x.1 == TICK_COMPACT).map(|x| x.0), Some(wrapped + 1));
        assert!(ticks(&d, &[]).iter().all(|x| x.1 != TICK_MATCH));
    }
}
