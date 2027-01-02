use super::pages::highlight_escaped;
use super::{
    DOWNLOADS_POPUP_MAX_HEIGHT, DownloadItem, DownloadStatus, PALETTE_MAX_HEIGHT, POPUP_MAX_HEIGHT, THEME_CSS,
    favicon_html, format_relative_time, short_host, strip_url_scheme, truncate_chars,
};
use crate::bookmarks::BookmarkNode;
use crate::cleaner::html_escape;
use crate::history::{SuggestKind, Suggestion};
use crate::icons::{Icon, svg};
use std::fmt::Write;

pub const WATERFALL_COL_WIDTH: u32 = 268;

pub fn bookmark_waterfall_width(col_count: usize) -> u32 {
    if col_count <= 1 {
        super::POPUP_WIDTH
    } else {
        (col_count as u32) * WATERFALL_COL_WIDTH
    }
}

pub struct BookmarkPopupColumn<'a> {
    pub title: &'a str,
    pub nodes: &'a [BookmarkNode],
    pub index_offset: usize,
    pub selected: Option<usize>,
    pub expanded_idx: Option<usize>,
    pub parent_spec: &'a str,
    pub can_add_folder: bool,
}

/// Ideal logical popup height for bookmark folder popups (34px rows + header + footer).
pub fn estimate_popup_height(item_count: usize, can_go_back: bool) -> u32 {
    let rows_h = (item_count.max(1) as u32) * 34 + 16;
    let header_h = if can_go_back { 38 } else { 36 };
    let footer_h = 36;
    (rows_h + header_h + footer_h).clamp(116, POPUP_MAX_HEIGHT)
}

const POPUP_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.shell { display: flex; flex-direction: column; width: 100%; height: 100%; border: 1px solid var(--border-strong); background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.hdr { position: relative; z-index: 1; display: flex; align-items: center; gap: 7px; height: 38px; padding: 0 10px 0 12px; border-bottom: 1px solid var(--divider); background: var(--surface-2); flex-shrink: 0; }
.back { display: flex; align-items: center; justify-content: center; width: 26px; height: 26px; border-radius: 999px; color: var(--text-2); transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.back:hover { background: var(--hover); color: var(--text); }
.back:active { transform: scale(0.9); }
.hdr-ico { color: var(--amber); display: inline-flex; }
.hdr-title { flex: 1; font-size: 12.5px; font-weight: 700; letter-spacing: -0.01em; color: var(--text); white-space: nowrap; overflow: hidden; }
.hdr-cnt { font-size: 10.5px; font-weight: 600; color: var(--text-2); padding: 1px 7px; border-radius: 999px; background: var(--surface-3); border: 1px solid var(--border); }
.hdr-btn { display: flex; align-items: center; justify-content: center; width: 26px; height: 26px; border-radius: 7px; color: var(--text-2); flex-shrink: 0; transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.hdr-btn:hover { background: var(--hover); color: var(--accent); }
.hdr-btn:active { background: var(--press); transform: scale(0.9); }
.list { flex: 1; min-height: 0; overflow-y: auto; padding: 6px; }
.row { display: flex; align-items: center; gap: 9px; height: 34px; padding: 0 10px; border-radius: 8px; font-size: 12.5px; color: var(--text); transition: background 80ms ease, color 80ms ease, box-shadow 80ms ease, transform 80ms var(--ease-out); }
.row:hover { background: var(--hover); transform: translateX(2px); }
.row:active { background: var(--press); transform: translateX(2px) scale(0.985); }
.row.sel { background: var(--surface-3); color: var(--text); font-weight: 600; box-shadow: inset 2px 0 0 var(--accent); }
.fico { color: var(--amber); opacity: 0.9; display: inline-flex; flex-shrink: 0; transition: transform 80ms var(--ease-out); }
.row:hover .fico { opacity: 1; transform: scale(1.06); }
.title { flex: 1; min-width: 0; white-space: nowrap; overflow: hidden; }
.row-acts { display: flex; align-items: center; gap: 3px; flex-shrink: 0; opacity: 0; transition: opacity 80ms ease; }
.row:hover .row-acts, .row.sel .row-acts { opacity: 1; }
.ract { display: flex; align-items: center; justify-content: center; width: 24px; height: 24px; border-radius: 6px; color: var(--text-3); flex-shrink: 0; transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.ract:hover { background: var(--press); color: var(--text); }
.ract:active { transform: scale(0.9); }
.ract.danger:hover { background: var(--danger-bg); color: var(--danger); }
.arrow { color: var(--text-3); display: inline-flex; flex-shrink: 0; transition: transform 90ms var(--ease-out), color 80ms ease; }
.row:hover .arrow { color: var(--text-2); transform: translateX(2px); }
.empty { padding: 18px; text-align: center; color: var(--text-3); font-size: 12px; }
.ftr { position: relative; z-index: 1; display: flex; align-items: center; justify-content: space-between; height: 36px; padding: 0 12px; border-top: 1px solid var(--divider); background: var(--surface-2); font-size: 11.5px; font-weight: 500; color: var(--text-2); flex-shrink: 0; transition: background 80ms ease, color 80ms ease; }
.ftr:hover { background: var(--hover); color: var(--text); }
.ftr:hover .svg-ico { color: var(--accent); }
.wf-shell { display: flex; flex-direction: column; width: 100%; height: 100%; border: 1px solid var(--border-strong); background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.wf-cols { display: flex; flex: 1; min-height: 0; width: 100%; overflow: hidden; }
.wf-col { display: flex; flex-direction: column; flex: 1 1 0; min-width: 0; border-left: 1px solid var(--divider); background: var(--surface); }
.wf-col:first-child { border-left: none; }
@keyframes rb-col-in { from { opacity: 0; transform: translateX(-8px); } to { opacity: 1; transform: translateX(0); } }
.wf-col.wf-new { animation: rb-col-in 110ms var(--ease-out) both; }
.row.expanded { background: var(--accent-bg); color: var(--accent-text); font-weight: 600; }
.row.expanded .arrow { color: var(--accent); transform: translateX(2px); }
"#;

/// Logical width of the page right-click menu.
pub const PAGE_MENU_WIDTH: u32 = 220;
/// `(action, label, icon, enabled)` rows of the page right-click menu; `None` = divider.
type MenuRow = Option<(&'static str, &'static str, Icon, bool)>;

fn page_menu_rows(translated: bool, can_back: bool, can_forward: bool) -> [MenuRow; 5] {
    [
        Some(("back", "⟦뒤로⟧", Icon::ArrowLeft, can_back)),
        Some(("forward", "⟦앞으로⟧", Icon::ArrowRight, can_forward)),
        Some(("reload", "⟦새로고침⟧", Icon::Reload, true)),
        None,
        Some((
            "translate",
            if translated {
                "⟦원문 보기⟧"
            } else {
                "⟦이 페이지 번역⟧"
            },
            Icon::Translate,
            true,
        )),
    ]
}

pub fn page_menu_height() -> u32 {
    // 4 rows × 30 + divider 9 + padding 2×5 + border 2.
    4 * 30 + 9 + 12
}

pub const TAB_GROUP_MENU_WIDTH: u32 = 228;
pub const CLEAR_DATA_WIDTH: u32 = 380;

pub fn tab_menu_height(pinned: bool, has_closed: bool, has_group: bool, other_groups: usize) -> u32 {
    let mut rows = 6u32; // reload, duplicate, pin, mute, close-others, close-right
    if !pinned {
        rows += 1; // new group
        if has_group {
            rows += 1; // ungroup
        }
        rows += other_groups.min(3) as u32;
        rows += 1; // close
    }
    if has_closed {
        rows += 1;
    }
    let divs = 3u32;
    rows * 30 + divs * 9 + 12
}

pub fn tab_group_menu_height() -> u32 {
    // colors row (34) + sep (9) + 4 rows (120) + pad (10) + border (2)
    34 + 9 + 4 * 30 + 12
}

pub fn clear_data_height() -> u32 {
    // header(42) + desc(28) + 4 rows(4*42=168) + gaps(20) + buttons(46) + pad(28) + border(2)
    334
}

/// Tab right-click context menu. Rows post `tm:<action>`.
pub fn render_tab_menu_html(
    pinned: bool,
    muted: bool,
    has_group: bool,
    other_groups: &[(u64, String)],
    can_close_others: bool,
    can_close_right: bool,
    has_closed: bool,
) -> String {
    let mut owned: Vec<(String, String, Icon, bool)> = Vec::new();
    let mut rows: Vec<Option<usize>> = Vec::new();
    let push = |rows: &mut Vec<Option<usize>>,
                owned: &mut Vec<(String, String, Icon, bool)>,
                a: &str,
                l: &str,
                i: Icon,
                on: bool| {
        let idx = owned.len();
        owned.push((a.to_string(), l.to_string(), i, on));
        rows.push(Some(idx));
    };
    push(&mut rows, &mut owned, "reload", "⟦새로고침⟧", Icon::Reload, true);
    push(&mut rows, &mut owned, "duplicate", "⟦탭 복제⟧", Icon::Copy, true);
    push(
        &mut rows,
        &mut owned,
        "pin",
        if pinned {
            "⟦탭 고정 해제⟧"
        } else {
            "⟦탭 고정⟧"
        },
        Icon::Bookmark,
        true,
    );
    push(
        &mut rows,
        &mut owned,
        "mute",
        if muted {
            "⟦사이트 소리 켜기⟧"
        } else {
            "⟦사이트 소리 끄기⟧"
        },
        if muted { Icon::VolumeOn } else { Icon::VolumeOff },
        true,
    );
    if !pinned {
        rows.push(None);
        push(
            &mut rows,
            &mut owned,
            "group-new",
            "⟦새 그룹에 추가⟧",
            Icon::Layers,
            true,
        );
        for (gid, name) in other_groups.iter().take(3) {
            let label = tr!("그룹으로 이동: {name}", name = name);
            push(
                &mut rows,
                &mut owned,
                &format!("group-move:{gid}"),
                &label,
                Icon::Layers,
                true,
            );
        }
        if has_group {
            push(
                &mut rows,
                &mut owned,
                "group-remove",
                "⟦그룹에서 제거⟧",
                Icon::Close,
                true,
            );
        }
    }
    rows.push(None);
    push(
        &mut rows,
        &mut owned,
        "close-others",
        "⟦다른 탭 닫기⟧",
        Icon::Close,
        can_close_others,
    );
    push(
        &mut rows,
        &mut owned,
        "close-right",
        "⟦오른쪽 탭 닫기⟧",
        Icon::ArrowRight,
        can_close_right,
    );
    if has_closed || !pinned {
        rows.push(None);
        if has_closed {
            push(
                &mut rows,
                &mut owned,
                "reopen",
                "⟦닫은 탭 다시 열기⟧",
                Icon::History,
                true,
            );
        }
        if !pinned {
            push(&mut rows, &mut owned, "close", "⟦탭 닫기⟧", Icon::Trash, true);
        }
    }
    let mut h = String::with_capacity(4096);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(
        r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.menu { width: 100%; height: 100%; padding: 5px; border: 1px solid var(--border-strong); border-radius: 0; background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.mi { display: flex; align-items: center; gap: 10px; height: 30px; padding: 0 10px; border-radius: 7px; font-size: 12.5px; color: var(--text); transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.mi:hover { background: var(--hover); transform: translateX(1.5px); }
.mi:active { background: var(--press); transform: translateX(1.5px) scale(0.98); }
.mi .ico { color: var(--text-2); display: inline-flex; transition: color 70ms ease; }
.mi:hover .ico { color: var(--text); }
.mi.off { color: var(--text-3); }
.mi.off .ico { color: var(--text-3); }
.mi.off:hover { background: transparent; transform: none; }
.sep { height: 1px; margin: 4px 6px; background: var(--divider); }
</style></head><body><div class="menu">"#,
    );
    for row in rows {
        match row {
            None => h.push_str(r#"<div class="sep"></div>"#),
            Some(i) => {
                let (action, label, icon, enabled) = &owned[i];
                if *enabled {
                    let _ = write!(
                        h,
                        r#"<div class="mi" data-action="tm:{action}"><span class="ico">{}</span><span>{label}</span></div>"#,
                        svg(*icon, 14)
                    );
                } else {
                    let _ = write!(
                        h,
                        r#"<div class="mi off"><span class="ico">{}</span><span>{label}</span></div>"#,
                        svg(*icon, 14)
                    );
                }
            }
        }
    }
    h.push_str("</div></body></html>");
    crate::i18n::localize(&h)
}

pub fn render_tab_group_menu_html(group_id: u64, color: crate::tabs::TabGroupColor, collapsed: bool) -> String {
    let mut swatches = String::new();
    for c in crate::tabs::TabGroupColor::ALL {
        let on = if c == color { " sw-dot on" } else { " sw-dot" };
        let key = c.css_key();
        let _ = write!(
            swatches,
            r#"<div class="{on}" data-action="tgm:color:{key}" style="background:var(--grp-{key})"></div>"#
        );
    }
    let toggle_lbl = if collapsed {
        "⟦그룹 펼치기⟧"
    } else {
        "⟦그룹 접기⟧"
    };
    let mut h = String::with_capacity(3072);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(
        r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.menu { width: 100%; height: 100%; padding: 5px; border: 1px solid var(--border-strong); background: var(--surface); }
.sw-row { display: flex; align-items: center; justify-content: space-between; height: 34px; padding: 0 10px; }
.sw-dot { width: 18px; height: 18px; border-radius: 999px; cursor: pointer; border: 2px solid transparent; transition: transform 70ms var(--ease-out); }
.sw-dot:hover { transform: scale(1.15); }
.sw-dot.on { border-color: var(--text); transform: scale(1.1); }
.mi { display: flex; align-items: center; gap: 10px; height: 30px; padding: 0 10px; border-radius: 7px; font-size: 12.5px; color: var(--text); transition: background 70ms ease, transform 70ms var(--ease-out); }
.mi:hover { background: var(--hover); transform: translateX(1.5px); }
.mi.danger { color: var(--danger); }
.sep { height: 1px; margin: 4px 6px; background: var(--divider); }
</style></head><body><div class="menu">"#,
    );
    let _ = write!(
        h,
        r#"<div class="sw-row">{swatches}</div><div class="sep"></div>
<div class="mi" data-action="tgm:add:{group_id}"><span class="ico">{plus}</span><span>⟦그룹에 새 탭 추가⟧</span></div>
<div class="mi" data-action="tgm:toggle:{group_id}"><span class="ico">{layers}</span><span>{toggle_lbl}</span></div>
<div class="mi" data-action="tgm:ungroup:{group_id}"><span class="ico">{x}</span><span>⟦그룹 해제⟧</span></div>
<div class="mi danger" data-action="tgm:close:{group_id}"><span class="ico">{trash}</span><span>⟦그룹 닫기⟧</span></div>
</div></body></html>"#,
        plus = svg(Icon::Plus, 14),
        layers = svg(Icon::Layers, 14),
        x = svg(Icon::Close, 14),
        trash = svg(Icon::Trash, 14),
    );
    crate::i18n::localize(&h)
}

pub fn render_clear_data_html(history: bool, cache: bool, cookies: bool, downloads: bool) -> String {
    let row = |id: &str, on: bool, title: &str, desc: &str| {
        let chk = if on { "cd-chk on" } else { "cd-chk" };
        let mark = if on { svg(Icon::Check, 11) } else { String::new() };
        format!(
            r#"<div class="cd-row" data-action="cd:toggle:{id}"><span class="{chk}">{mark}</span><span class="cd-txt"><span class="cd-t">{title}</span><span class="cd-d">{desc}</span></span></div>"#
        )
    };
    let mut h = String::with_capacity(4096);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(
        r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.cd-shell { display: flex; flex-direction: column; width: 100%; height: 100%; border: 1px solid var(--border-strong); background: var(--surface); padding: 14px 16px; gap: 10px; }
.cd-hdr { display: flex; align-items: center; justify-content: space-between; font-size: 14px; font-weight: 700; }
.cd-sub { font-size: 11.5px; color: var(--text-2); }
.cd-list { display: flex; flex-direction: column; gap: 6px; flex: 1; }
.cd-row { display: flex; align-items: flex-start; gap: 10px; padding: 8px 10px; border-radius: 10px; border: 1px solid var(--border); background: var(--surface-2); transition: background 70ms ease, border-color 70ms ease; }
.cd-row:hover { background: var(--hover); border-color: var(--border-strong); }
.cd-chk { width: 16px; height: 16px; margin-top: 2px; border-radius: 5px; border: 1.5px solid var(--border-strong); background: var(--surface); display: inline-flex; align-items: center; justify-content: center; flex-shrink: 0; color: #fff; }
.cd-chk.on { background: var(--accent); border-color: var(--accent); }
.cd-txt { display: flex; flex-direction: column; gap: 1px; }
.cd-t { font-size: 12.5px; font-weight: 600; color: var(--text); }
.cd-d { font-size: 11px; color: var(--text-3); }
.cd-btns { display: flex; justify-content: flex-end; gap: 8px; padding-top: 4px; }
.cd-btn { height: 32px; padding: 0 14px; border-radius: 999px; border: 1px solid var(--border); background: var(--surface); font-size: 12px; font-weight: 600; color: var(--text); display: inline-flex; align-items: center; transition: background 70ms ease, transform 70ms var(--ease-out); }
.cd-btn:hover { background: var(--hover); }
.cd-btn:active { transform: scale(0.96); }
.cd-btn.danger { background: var(--danger); border-color: var(--danger); color: #fff; }
.cd-btn.danger:hover { opacity: 0.9; }
</style></head><body><div class="cd-shell">"#,
    );
    let _ = write!(
        h,
        r#"<div class="cd-hdr"><span>⟦인터넷 사용 기록 삭제⟧</span><div class="cd-btn" style="height:26px;padding:0 8px" data-action="cd:cancel">{close}</div></div>
<div class="cd-sub">⟦삭제할 항목을 선택하세요. 다운로드한 실제 파일은 유지됩니다.⟧</div>
<div class="cd-list">{r1}{r2}{r3}{r4}</div>
<div class="cd-btns"><div class="cd-btn" data-action="cd:cancel">⟦취소⟧</div><div class="cd-btn danger" data-action="cd:confirm">⟦데이터 삭제⟧</div></div>
</div></body></html>"#,
        close = svg(Icon::Close, 12),
        r1 = row("history", history, "⟦방문 기록⟧", "⟦로컬 방문 기록 전체 삭제⟧"),
        r2 = row("cache", cache, "⟦캐시 및 파비콘⟧", "⟦저장된 페이지·아이콘 캐시 삭제⟧"),
        r3 = row(
            "cookies",
            cookies,
            "⟦쿠키 및 사이트 데이터⟧",
            "⟦JS 웹뷰 캐시·로그인 정보 포함 전체 초기화⟧",
        ),
        r4 = row(
            "downloads",
            downloads,
            "⟦다운로드 목록⟧",
            "⟦목록만 비움 (실제 파일 유지)⟧"
        ),
    );
    crate::i18n::localize(&h)
}

/// Kind of bookmark right-click context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookmarkMenuKind {
    Url,
    Folder,
    BarBackground,
}

/// Logical width of the bookmark bar right-click menu.
pub const BOOKMARK_MENU_WIDTH: u32 = 200;

pub fn bookmark_menu_height(kind: BookmarkMenuKind) -> u32 {
    // Rows × 30 + optional divider 9 + padding 2×5 + border 2.
    match kind {
        BookmarkMenuKind::Url => 4 * 30 + 9 + 12,
        BookmarkMenuKind::Folder => 3 * 30 + 9 + 12,
        BookmarkMenuKind::BarBackground => 2 * 30 + 12,
    }
}

/// Bookmark right-click context menu. Rows post `bm-ctx:<cmd>`.
pub fn render_bookmark_menu_html(kind: BookmarkMenuKind) -> String {
    let mut h = String::with_capacity(2048);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(
        r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.menu { width: 100%; height: 100%; padding: 5px; border: 1px solid var(--border-strong); border-radius: 0; background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.mi { display: flex; align-items: center; gap: 10px; height: 30px; padding: 0 10px; border-radius: 7px; font-size: 12.5px; color: var(--text); transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.mi:hover { background: var(--hover); transform: translateX(1.5px); }
.mi:active { background: var(--press); transform: translateX(1.5px) scale(0.98); }
.mi .ico { color: var(--text-2); display: inline-flex; transition: color 70ms ease; }
.mi:hover .ico { color: var(--text); }
.mi.danger { color: var(--danger); }
.mi.danger .ico { color: var(--danger); }
.mi.danger:hover { background: var(--danger-bg); }
.mi.danger:hover .ico { color: var(--danger); }
.sep { height: 1px; margin: 4px 6px; background: var(--divider); }
</style></head><body><div class="menu">"#,
    );
    match kind {
        BookmarkMenuKind::Url => {
            let _ = write!(
                h,
                r#"<div class="mi" data-action="bm-ctx:open-new-tab"><span class="ico">{ext}</span><span>⟦새 탭에서 열기⟧</span></div>
<div class="mi" data-action="bm-ctx:edit"><span class="ico">{edit}</span><span>⟦수정…⟧</span></div>
<div class="mi" data-action="bm-ctx:copy-url"><span class="ico">{copy}</span><span>⟦URL 복사⟧</span></div>
<div class="sep"></div>
<div class="mi danger" data-action="bm-ctx:delete"><span class="ico">{trash}</span><span>⟦삭제⟧</span></div>"#,
                ext = svg(Icon::ExternalLink, 14),
                edit = svg(Icon::Edit, 14),
                copy = svg(Icon::Copy, 14),
                trash = svg(Icon::Trash, 14),
            );
        }
        BookmarkMenuKind::Folder => {
            let _ = write!(
                h,
                r#"<div class="mi" data-action="bm-ctx:edit"><span class="ico">{edit}</span><span>⟦이름 변경…⟧</span></div>
<div class="mi" data-action="bm-ctx:add-folder"><span class="ico">{fplus}</span><span>⟦새 폴더 추가…⟧</span></div>
<div class="sep"></div>
<div class="mi danger" data-action="bm-ctx:delete"><span class="ico">{trash}</span><span>⟦삭제⟧</span></div>"#,
                edit = svg(Icon::Edit, 14),
                fplus = svg(Icon::FolderPlus, 14),
                trash = svg(Icon::Trash, 14),
            );
        }
        BookmarkMenuKind::BarBackground => {
            let _ = write!(
                h,
                r#"<div class="mi" data-action="bm-ctx:add-folder"><span class="ico">{fplus}</span><span>⟦새 폴더 추가…⟧</span></div>
<div class="mi" data-action="bm-ctx:manager"><span class="ico">{ext}</span><span>⟦북마크 관리자 열기⟧</span></div>"#,
                fplus = svg(Icon::FolderPlus, 14),
                ext = svg(Icon::ExternalLink, 14),
            );
        }
    }
    h.push_str("</div></body></html>");
    crate::i18n::localize(&h)
}

/// Logical width of the bookmark editor dialog popup.
pub const BOOKMARK_EDITOR_WIDTH: u32 = 360;

pub fn bookmark_editor_height(has_url: bool, has_error: bool) -> u32 {
    (if has_url { 300 } else { 172 }) + if has_error { 36 } else { 0 }
}

const BM_EDITOR_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.ed-shell { display: flex; flex-direction: column; width: 100%; height: 100%; border: 1px solid var(--border-strong); background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.ed-hdr { display: flex; align-items: center; justify-content: space-between; height: 38px; padding: 0 10px 0 14px; border-bottom: 1px solid var(--divider); background: var(--surface-2); flex-shrink: 0; }
.ed-title { font-size: 13px; font-weight: 700; color: var(--text); }
.ed-close { display: flex; align-items: center; justify-content: center; width: 28px; height: 28px; border-radius: 999px; color: var(--text-2); transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.ed-close:hover { background: var(--hover); color: var(--text); }
.ed-close:active { transform: scale(0.9); }
.ed-body { flex: 1; display: flex; flex-direction: column; gap: 10px; padding: 14px; }
.field { display: flex; flex-direction: column; gap: 4px; }
.lbl { font-size: 11.5px; font-weight: 600; color: var(--text-2); }
.ed-input {
  width: 100%; height: 32px; padding: 0 10px; border-radius: 8px;
  border: 1px solid var(--border-strong); background: var(--omni);
  color: var(--text); font-size: 12.5px; outline: none; user-select: text; cursor: text;
  transition: background 80ms ease, border-color 80ms ease, box-shadow 80ms ease;
}
.ed-input:focus { background: var(--surface); border-color: var(--accent); box-shadow: 0 0 0 3px var(--accent-ring); }
.ed-err { font-size: 11.5px; color: var(--danger); line-height: 1.3; }
.ed-ftr { display: flex; align-items: center; justify-content: flex-end; gap: 8px; height: 44px; padding: 0 14px; border-top: 1px solid var(--divider); background: var(--surface-2); flex-shrink: 0; }
.ed-btn {
  display: inline-flex; align-items: center; justify-content: center; height: 28px; padding: 0 14px;
  border-radius: 999px; border: 1px solid var(--border-strong); background: var(--surface);
  font-size: 12px; font-weight: 600; color: var(--text);
  transition: background 70ms ease, opacity 70ms ease, transform 70ms var(--ease-out);
}
.ed-btn:hover { background: var(--hover); }
.ed-btn:active { background: var(--press); transform: scale(0.96); }
.ed-btn.primary { background: var(--ink); border-color: var(--ink); color: var(--ink-fg); }
.ed-btn.primary:hover { opacity: 0.88; }
"#;

pub fn render_bookmark_editor_html(
    heading: &str,
    title_val: &str,
    url_val: Option<&str>,
    note_val: Option<&str>,
    submit_label: &str,
    error: Option<&str>,
) -> String {
    let mut h = String::with_capacity(3200);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(BM_EDITOR_CSS);
    let url_field = match url_val {
        Some(u) => format!(
            r#"<div class="field"><span class="lbl">URL</span><input id="bm-url-input" class="ed-input" type="text" value="{}" placeholder="https://..." /></div>"#,
            html_escape(u),
        ),
        None => String::new(),
    };
    let note_field = match note_val {
        Some(n) => format!(
            r#"<div class="field"><span class="lbl">⟦설명 / 메모⟧</span><input id="bm-note-input" class="ed-input" type="text" value="{}" placeholder="⟦이 북마크에 대한 설명이나 메모⟧" /></div>"#,
            html_escape(n),
        ),
        None => String::new(),
    };
    let err_html = match error {
        Some(msg) if !msg.is_empty() => format!(r#"<div class="ed-err">{}</div>"#, html_escape(msg)),
        _ => String::new(),
    };
    let _ = write!(
        h,
        r#"</style></head><body><div class="ed-shell">
<div class="ed-hdr"><span class="ed-title">{heading}</span><div class="ed-close" data-action="bm-edit:cancel" title="⟦닫기⟧">{close}</div></div>
<div class="ed-body">
  <div class="field"><span class="lbl">⟦이름⟧</span><input id="bm-title-input" class="ed-input" type="text" value="{title}" /></div>
  {url_field}
  {note_field}
  {err_html}
</div>
<div class="ed-ftr">
  <div class="ed-btn" data-action="bm-edit:cancel">⟦취소⟧</div>
  <div class="ed-btn primary" data-action="bm-edit:save">{submit}</div>
</div>
</div></body></html>"#,
        heading = html_escape(heading),
        close = svg(Icon::Close, 13),
        title = html_escape(title_val),
        submit = html_escape(submit_label),
    );
    crate::i18n::localize(&h)
}

/// Page right-click menu (Clean mode). Rows post `pm:<chrome action>`.
pub fn render_page_menu_html(translated: bool, can_back: bool, can_forward: bool) -> String {
    let mut h = String::with_capacity(4096);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(
        r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.menu { width: 100%; height: 100%; padding: 5px; border: 1px solid var(--border-strong); border-radius: 0; background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.mi { display: flex; align-items: center; gap: 10px; height: 30px; padding: 0 10px; border-radius: 7px; font-size: 12.5px; color: var(--text); transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out); }
.mi:hover { background: var(--hover); transform: translateX(1.5px); }
.mi:active { background: var(--press); transform: translateX(1.5px) scale(0.98); }
.mi .ico { color: var(--text-2); display: inline-flex; transition: color 70ms ease; }
.mi:hover .ico { color: var(--text); }
.mi.off { color: var(--text-3); }
.mi.off .ico { color: var(--text-3); }
.mi.off:hover { background: transparent; transform: none; }
.sep { height: 1px; margin: 4px 6px; background: var(--divider); }
</style></head><body><div class="menu">"#,
    );
    for row in page_menu_rows(translated, can_back, can_forward) {
        match row {
            None => h.push_str(r#"<div class="sep"></div>"#),
            Some((action, label, icon, true)) => {
                let _ = write!(
                    h,
                    r#"<div class="mi" data-action="pm:{action}"><span class="ico">{}</span><span>{label}</span></div>"#,
                    svg(icon, 14)
                );
            }
            Some((_, label, icon, false)) => {
                let _ = write!(
                    h,
                    r#"<div class="mi off"><span class="ico">{}</span><span>{label}</span></div>"#,
                    svg(icon, 14)
                );
            }
        }
    }
    h.push_str("</div></body></html>");
    crate::i18n::localize(&h)
}

/// Renders one or more side-by-side waterfall columns for nested bookmark folders.
pub fn render_bookmark_waterfall_html(columns: &[BookmarkPopupColumn<'_>]) -> String {
    let mut h = String::with_capacity(4096 + columns.len() * 2048);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(POPUP_CSS);
    h.push_str(r#"</style></head><body><div class="wf-shell"><div class="wf-cols">"#);

    let folder_svg = svg(Icon::Folder, 14);
    let chev_svg = svg(Icon::ChevronRight, 13);
    let edit_svg = svg(Icon::Edit, 12);
    let trash_svg = svg(Icon::Trash, 12);
    let add_svg = svg(Icon::FolderPlus, 13);
    let last_col = columns.len().saturating_sub(1);

    for (col_idx, col) in columns.iter().enumerate() {
        let col_cls = if col_idx == last_col && columns.len() > 1 {
            "wf-col wf-new"
        } else {
            "wf-col"
        };
        let add_btn = if col.can_add_folder {
            format!(
                r#"<div class="hdr-btn" data-action="popup-add-folder:{}" title="⟦새 폴더 추가⟧">{add_svg}</div>"#,
                html_escape(col.parent_spec),
            )
        } else {
            String::new()
        };
        let _ = write!(
            h,
            r#"<div class="{col_cls}" data-bm-col="{}"><div class="hdr"><span class="hdr-ico">{folder_svg}</span><div class="hdr-title">{}</div>{add_btn}<span class="hdr-cnt num">{}</span></div><div class="list">"#,
            html_escape(col.parent_spec),
            html_escape(col.title),
            col.nodes.len(),
        );
        for (idx, node) in col.nodes.iter().enumerate() {
            let abs_idx = col.index_offset + idx;
            let is_expanded = matches!(node, BookmarkNode::Folder(_)) && col.expanded_idx == Some(abs_idx);
            let cls = match (col.selected == Some(idx), is_expanded) {
                (true, true) => "row sel expanded",
                (true, false) => "row sel",
                (false, true) => "row expanded",
                (false, false) => "row",
            };
            let item_spec = format!("{}-{abs_idx}", col.parent_spec);
            let acts = format!(
                r#"<span class="row-acts"><span class="ract" data-action="popup-edit:{item_spec}" title="⟦수정⟧">{edit_svg}</span><span class="ract danger" data-action="popup-del:{item_spec}" title="⟦삭제⟧">{trash_svg}</span></span>"#
            );
            match node {
                BookmarkNode::Folder(folder) => {
                    let _ = write!(
                        h,
                        r#"<div class="{cls}" data-action="popup-enter:{col_idx}:{abs_idx}" data-bm-spec="{item_spec}"><span class="fico">{folder_svg}</span><span class="title">{}</span>{acts}<span class="arrow">{chev_svg}</span></div>"#,
                        html_escape(&truncate_chars(&folder.title, 22)),
                    );
                }
                BookmarkNode::Url(item) => {
                    let _ = write!(
                        h,
                        r#"<div class="{cls}" data-action="popup-open:{url}" data-bm-spec="{item_spec}" data-bm-url="{url}">{fav}<span class="title">{name}</span>{acts}</div>"#,
                        url = html_escape(&item.url),
                        fav = favicon_html(&item.title, &item.url),
                        name = html_escape(&truncate_chars(&item.title, 26)),
                    );
                }
            }
        }
        if col.nodes.is_empty() {
            h.push_str(r#"<div class="empty">⟦비어 있는 폴더입니다.⟧</div>"#);
        }
        h.push_str("</div></div>");
    }
    let _ = write!(
        h,
        r#"</div><div class="ftr" data-action="popup-manager"><span>⟦북마크 관리자 열기⟧</span>{}</div></div></body></html>"#,
        svg(Icon::ExternalLink, 12),
    );
    crate::i18n::localize(&h)
}

/// Address-bar suggestion dropdown height: 38px rows + padding + 30px footer hint.
pub fn suggest_popup_height(rows: usize) -> u32 {
    // Clamp like estimate_popup_height so a full suggestion list can't overflow the screen.
    let rows = rows.min(7);
    ((rows as u32) * 38 + 12 + 30).clamp(80, 480)
}

const SUGGEST_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.shell { display: flex; flex-direction: column; height: 100vh; border: 1px solid var(--border-strong); background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.list { flex: 1; padding: 6px; overflow: hidden; }
.row {
  position: relative; display: flex; align-items: center; gap: 10px;
  height: 38px; padding: 0 12px; border-radius: 9px;
  font-size: 13px; white-space: nowrap; overflow: hidden;
  transition: background 75ms ease, color 75ms ease, box-shadow 75ms ease, transform 75ms var(--ease-out);
}
.row:hover { background: var(--hover); transform: translateX(1.5px); }
.row.sel { background: var(--surface-3); color: var(--text); box-shadow: inset 2px 0 0 var(--accent); }
.sico { width: 16px; display: inline-flex; align-items: center; justify-content: center; color: var(--text-2); flex-shrink: 0; }
.row.sel .sico { color: var(--accent); }
.main { display: flex; align-items: center; gap: 8px; flex: 1; min-width: 0; overflow: hidden; }
.title { flex: 0 1 auto; min-width: 0; overflow: hidden; font-weight: 500; }
.url { flex: 1 1 0; min-width: 0; overflow: hidden; color: var(--text-3); font-size: 12px; }
.row.sel .url { color: var(--text-2); }
.hl { font-weight: 700; color: var(--accent); }
.row.sel .hl { color: var(--accent-text); text-decoration: underline; }
.badge {
  font-size: 10.5px; font-weight: 600; padding: 2px 7px;
  border-radius: 999px; background: var(--surface-3); color: var(--text-2); flex-shrink: 0;
}
.badge.tab { background: var(--green-bg); color: var(--green-text); }
.badge.bm { background: var(--amber-bg); color: var(--amber-text); }
.row.sel .badge { background: var(--surface); color: var(--text); }
.ftr {
  display: flex; align-items: center; justify-content: space-between;
  height: 30px; padding: 0 12px; border-top: 1px solid var(--divider);
  background: var(--surface-2); font-size: 11px; color: var(--text-3); flex-shrink: 0;
}
"#;

/// Suggestion rows for the address bar; `selected` is highlighted (Enter opens it).
pub fn render_suggest_popup_html(rows: &[Suggestion], selected: usize, query: &str) -> String {
    let mut h = String::with_capacity(3072 + rows.len() * 440);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(SUGGEST_CSS);
    h.push_str(r#"</style></head><body><div class="shell"><div class="list">"#);
    for (i, row) in rows.iter().enumerate() {
        let sel = if i == selected { " sel" } else { "" };
        let (icon, title_html, detail_html, badge_cls, badge_lbl) = match row.kind {
            SuggestKind::Typed if crate::prefs::SearchEngine::is_search_url(&row.url) => (
                format!(r#"<span class="sico">{}</span>"#, svg(Icon::Search, 14)),
                html_escape(&truncate_chars(&row.title, 56)),
                tr!(
                    "{engine}에서 검색",
                    engine = if row.url.contains("search.naver.com") {
                        "Naver"
                    } else if row.url.contains("duckduckgo.com") {
                        "DuckDuckGo"
                    } else if row.url.contains("bing.com/search") {
                        "Bing"
                    } else {
                        "Google"
                    }
                ),
                "badge",
                tr!("검색"),
            ),
            SuggestKind::Typed => (
                format!(r#"<span class="sico">{}</span>"#, svg(Icon::ArrowRight, 14)),
                html_escape(&truncate_chars(&row.url, 64)),
                tr!("직접 이동").to_string(),
                "badge",
                tr!("이동"),
            ),
            SuggestKind::OpenTab => {
                let title = if row.title.trim().is_empty() {
                    &row.url
                } else {
                    &row.title
                };
                (
                    favicon_html(&row.title, &row.url),
                    highlight_escaped(&truncate_chars(title, 46), query),
                    highlight_escaped(&truncate_chars(strip_url_scheme(&row.url), 64), query),
                    "badge tab",
                    tr!("열린 탭"),
                )
            }
            SuggestKind::Bookmark => {
                let title = if row.title.trim().is_empty() {
                    &row.url
                } else {
                    &row.title
                };
                (
                    favicon_html(&row.title, &row.url),
                    highlight_escaped(&truncate_chars(title, 46), query),
                    highlight_escaped(&truncate_chars(strip_url_scheme(&row.url), 64), query),
                    "badge bm",
                    tr!("북마크"),
                )
            }
            SuggestKind::History => {
                let title = if row.title.trim().is_empty() {
                    &row.url
                } else {
                    &row.title
                };
                (
                    favicon_html(&row.title, &row.url),
                    highlight_escaped(&truncate_chars(title, 46), query),
                    highlight_escaped(&truncate_chars(strip_url_scheme(&row.url), 64), query),
                    "badge",
                    tr!("방문 기록"),
                )
            }
        };
        let _ = write!(
            h,
            r#"<div class="row{sel}" data-action="popup-open:{url}">{icon}<div class="main"><span class="title">{title_html}</span><span class="url">— {detail_html}</span></div><span class="{badge_cls}">{badge_lbl}</span></div>"#,
            url = html_escape(&row.url),
        );
    }
    h.push_str(
        r#"</div><div class="ftr"><span><kbd>↑</kbd> <kbd>↓</kbd> ⟦탐색 ·⟧ <kbd>Enter</kbd> ⟦열기 ·⟧ <kbd>Alt+Enter</kbd> ⟦새 탭⟧</span><span><kbd>Esc</kbd> ⟦닫기⟧</span></div></div></body></html>"#,
    );
    crate::i18n::localize(&h)
}

// ── Command Palette (`Ctrl+K`) ──

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PaletteFilter {
    #[default]
    All,
    Commands,
    Tabs,
    Bookmarks,
    History,
}

impl PaletteFilter {
    pub const ALL: [Self; 5] = [Self::All, Self::Commands, Self::Tabs, Self::Bookmarks, Self::History];

    pub fn id(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Commands => "cmd",
            Self::Tabs => "tabs",
            Self::Bookmarks => "bm",
            Self::History => "hist",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "all" => Some(Self::All),
            "cmd" => Some(Self::Commands),
            "tabs" => Some(Self::Tabs),
            "bm" => Some(Self::Bookmarks),
            "hist" => Some(Self::History),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("전체"),
            Self::Commands => tr!("명령"),
            Self::Tabs => tr!("탭"),
            Self::Bookmarks => tr!("북마크"),
            Self::History => tr!("기록"),
        }
    }

    pub fn step(self, forward: bool) -> Self {
        let len = Self::ALL.len();
        let idx = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        let next = if forward {
            (idx + 1) % len
        } else {
            (idx + len - 1) % len
        };
        Self::ALL[next]
    }
}

#[derive(Debug, Clone)]
pub struct PaletteEntry {
    pub action: String,
    pub category: &'static str,
    pub title: String,
    pub subtitle: String,
    pub shortcut: &'static str,
    pub badge: String,
    pub icon_kind: PaletteIcon,
}

#[derive(Debug, Clone, Copy)]
pub enum PaletteIcon {
    Tab,
    Command,
    Bookmark,
    History,
    Search,
    Theme,
    Shield,
    Zap,
    Book,
    Memory,
}

const PALETTE_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.shell { display: flex; flex-direction: column; width: 100%; height: 100%; border: 1px solid var(--border-strong); background: var(--surface); box-shadow: inset 0 1px 0 var(--tab-specular); }
.search-row {
  display: flex; align-items: center; gap: 10px; height: 50px;
  padding: 0 14px; border-bottom: 1px solid var(--divider); background: var(--surface); flex-shrink: 0;
}
.search-ico { color: var(--accent); display: inline-flex; flex-shrink: 0; }
#palette-input {
  flex: 1; height: 34px; border: none; background: transparent;
  color: var(--text); font-size: 14px; outline: none;
}
.pfilters {
  display: flex; align-items: center; gap: 6px; height: 38px;
  padding: 0 12px; border-bottom: 1px solid var(--divider);
  background: var(--surface-2); flex-shrink: 0;
}
.pchip {
  display: inline-flex; align-items: center; gap: 5px; height: 26px; padding: 0 11px;
  border-radius: 999px; border: 1px solid transparent; background: transparent;
  font-size: 11.5px; font-weight: 600; color: var(--text-2); cursor: pointer;
  transition: background 80ms ease, color 80ms ease, border-color 80ms ease, transform 70ms var(--ease-out);
}
.pchip:hover { background: var(--hover); color: var(--text); }
.pchip:active { transform: scale(0.94); }
.pchip.on { background: var(--ink); color: var(--ink-fg); box-shadow: var(--shadow-xs); }
.pcount { margin-left: auto; font-size: 11px; color: var(--text-3); padding-right: 2px; }
.list { flex: 1; min-height: 0; overflow-y: auto; padding: 6px; }
.cat { padding: 7px 10px 4px; font-size: 11px; font-weight: 600; color: var(--text-3); letter-spacing: 0.03em; }
.row {
  display: flex; align-items: center; gap: 10px; height: 38px;
  padding: 0 10px; border-radius: 9px; font-size: 13px; color: var(--text);
  transition: background 70ms ease, color 70ms ease, box-shadow 70ms ease, transform 70ms var(--ease-out);
}
.row:hover { background: var(--hover); transform: translateX(1.5px); }
.row:active { background: var(--press); transform: translateX(1.5px) scale(0.99); }
.row.sel {
  background: var(--surface-3); color: var(--text);
  box-shadow: inset 2px 0 0 var(--accent);
}
.pico {
  width: 24px; height: 24px; border-radius: 7px;
  display: inline-flex; align-items: center; justify-content: center;
  background: var(--surface-2); color: var(--text-2); flex-shrink: 0;
  transition: background 80ms ease, color 80ms ease;
}
.row.sel .pico { background: var(--ink); color: var(--ink-fg); }
.pmain { display: flex; align-items: baseline; gap: 8px; flex: 1; min-width: 0; overflow: hidden; }
.ptitle { font-weight: 500; white-space: nowrap; overflow: hidden; flex-shrink: 0; max-width: 58%; }
.psub { font-size: 11.5px; color: var(--text-3); white-space: nowrap; overflow: hidden; flex: 1; }
.row.sel .psub { color: var(--text-2); }
.pbadge {
  font-size: 10.5px; font-weight: 600; padding: 2px 7px;
  border-radius: 999px; background: var(--surface-2); border: 1px solid var(--border);
  color: var(--text-2); flex-shrink: 0; white-space: nowrap;
}
.row.sel .pbadge { background: var(--surface); border-color: var(--border-strong); color: var(--accent-text); }
.hl { font-weight: 700; color: var(--accent); }
.empty { padding: 28px; text-align: center; font-size: 13px; color: var(--text-3); }
.ftr {
  display: flex; align-items: center; justify-content: space-between; height: 32px;
  padding: 0 14px; border-top: 1px solid var(--divider); background: var(--surface-2);
  font-size: 11px; color: var(--text-3); flex-shrink: 0;
}
"#;

pub fn palette_popup_height(item_count: usize, category_count: usize) -> u32 {
    let rows = (item_count.max(1) as u32) * 38;
    let cats = (category_count as u32) * 26;
    (50 + 38 + rows + cats + 14 + 32).clamp(198, PALETTE_MAX_HEIGHT)
}

pub fn render_command_palette_filters_html(active: PaletteFilter, item_count: usize) -> String {
    let mut h = String::with_capacity(512);
    for f in PaletteFilter::ALL {
        let cls = if f == active { "pchip on" } else { "pchip" };
        let _ = write!(
            h,
            r#"<div class="{cls}" data-action="palette-filter:{}">{}</div>"#,
            f.id(),
            html_escape(f.label()),
        );
    }
    let _ = write!(h, r#"<span class="pcount num">{item_count}</span>"#);
    h
}

pub fn render_command_palette_shell_html(
    query: &str,
    filter: PaletteFilter,
    item_count: usize,
    list_html: &str,
) -> String {
    let mut h = String::with_capacity(4096 + list_html.len());
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(PALETTE_CSS);
    let filters_html = render_command_palette_filters_html(filter, item_count);
    let _ = write!(
        h,
        r#"</style></head><body><div class="shell">
<div class="search-row"><span class="search-ico">{search}</span><input id="palette-input" type="text" value="{q}" placeholder="⟦열린 탭, 명령, 북마크, 방문 기록 검색...⟧" /><kbd>Esc</kbd></div>
<div id="palette-filters" class="pfilters">{filters_html}</div>
<div id="palette-list" class="list">{list_html}</div>
<div class="ftr"><span><kbd>Tab</kbd> ⟦필터 ·⟧ <kbd>↑</kbd> <kbd>↓</kbd> ⟦이동 ·⟧ <kbd>Enter</kbd> ⟦실행⟧</span><span>⟦명령 팔레트⟧</span></div>
</div></body></html>"#,
        search = svg(Icon::Command, 16),
        q = html_escape(query),
    );
    crate::i18n::localize(&h)
}

pub fn render_command_palette_list_html(items: &[PaletteEntry], selected: usize, query: &str) -> String {
    if items.is_empty() {
        return crate::i18n::localize(r#"<div class="empty">⟦일치하는 탭, 명령 또는 북마크가 없습니다.⟧</div>"#);
    }
    let mut h = String::with_capacity(items.len() * 360);
    let mut last_cat = "";
    for (idx, item) in items.iter().enumerate() {
        if item.category != last_cat {
            last_cat = item.category;
            let _ = write!(h, r#"<div class="cat">{}</div>"#, html_escape(last_cat));
        }
        let sel = if idx == selected { " sel" } else { "" };
        let ico = match item.icon_kind {
            PaletteIcon::Tab => svg(Icon::PanelTop, 13),
            PaletteIcon::Command => svg(Icon::Command, 13),
            PaletteIcon::Bookmark => svg(Icon::Bookmark, 13),
            PaletteIcon::History => svg(Icon::History, 13),
            PaletteIcon::Search => svg(Icon::Search, 13),
            PaletteIcon::Theme => svg(Icon::Sun, 13),
            PaletteIcon::Shield => svg(Icon::ShieldCheck, 13),
            PaletteIcon::Zap => svg(Icon::Zap, 13),
            PaletteIcon::Book => svg(Icon::BookOpen, 13),
            PaletteIcon::Memory => svg(Icon::Cpu, 13),
        };
        let badge = if item.badge.is_empty() {
            String::new()
        } else {
            format!(r#"<span class="pbadge num">{}</span>"#, html_escape(&item.badge))
        };
        let kbd = if item.shortcut.is_empty() {
            String::new()
        } else {
            format!("<kbd>{}</kbd>", html_escape(item.shortcut))
        };
        let _ = write!(
            h,
            r#"<div class="row{sel}"{sel_id} data-action="palette-exec:{idx}"><span class="pico">{ico}</span><div class="pmain"><span class="ptitle">{title}</span><span class="psub">{sub}</span></div>{badge}{kbd}</div>"#,
            sel_id = if idx == selected { r#" id="palette-sel""# } else { "" },
            title = highlight_escaped(&truncate_chars(&item.title, 38), query),
            sub = html_escape(&truncate_chars(&item.subtitle, 44)),
        );
    }
    crate::i18n::localize(&h)
}

// ── Find in Page Bar (`Ctrl+F`) ──

const FIND_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.find-shell {
  display: flex; align-items: center; gap: 6px; width: 100%; height: 100%;
  padding: 0 8px 0 12px; border: 1px solid var(--border-strong); background: var(--surface);
}
.find-shell:focus-within { border-color: var(--accent); }
.find-ico { color: var(--accent); display: inline-flex; flex-shrink: 0; }
#find-input {
  flex: 1; min-width: 80px; height: 30px; padding: 0 6px; border-radius: 6px;
  border: none; background: transparent;
  color: var(--text); font-size: 13px; outline: none;
}
#find-count {
  font-size: 11.5px; font-weight: 600; color: var(--text-2); padding: 2px 7px; border-radius: 6px;
  background: var(--surface-3); white-space: nowrap; flex-shrink: 0;
}
#find-count.none { color: var(--danger); background: var(--danger-bg); }
.fbtn {
  display: flex; align-items: center; justify-content: center;
  width: 28px; height: 28px; border-radius: 999px; color: var(--text-2); flex-shrink: 0;
  transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out);
}
.fbtn:hover { background: var(--hover); color: var(--text); }
.fbtn:active { background: var(--press); transform: scale(0.9); }
"#;

pub fn render_find_bar_html(query: &str, count_label: &str, no_match: bool) -> String {
    let mut h = String::with_capacity(2048);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(FIND_CSS);
    let cnt_cls = if no_match { "num none" } else { "num" };
    let _ = write!(
        h,
        r#"</style></head><body><div class="find-shell">
<span class="find-ico">{search}</span>
<input id="find-input" type="text" value="{q}" placeholder="⟦페이지 내 찾기...⟧" />
<span id="find-count" class="{cnt_cls}">{cnt}</span>
<div class="fbtn" data-action="find-prev" title="⟦이전 찾기⟧">{up}</div>
<div class="fbtn" data-action="find-next" title="⟦다음 찾기⟧">{down}</div>
<div class="fbtn" data-action="find-close" title="⟦닫기⟧">{close}</div>
</div></body></html>"#,
        search = svg(Icon::Search, 14),
        q = html_escape(query),
        cnt = html_escape(count_label),
        up = svg(Icon::ChevronUp, 14),
        down = svg(Icon::ChevronDown, 14),
        close = svg(Icon::Close, 13),
    );
    crate::i18n::localize(&h)
}

// ── Downloads Popup (`Ctrl+J` / Toolbar Download Button) ──

pub fn downloads_popup_height(item_count: usize) -> u32 {
    if item_count == 0 {
        return 174;
    }
    let rows = (item_count.min(6) as u32) * 58;
    (44 + rows + 14 + 38).clamp(174, DOWNLOADS_POPUP_MAX_HEIGHT)
}

fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", (b / KB).max(1.0))
    } else {
        format!("{bytes} B")
    }
}

const DOWNLOADS_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.dl-shell {
  display: flex; flex-direction: column; width: 100%; height: 100%;
  border: 1px solid var(--border-strong); background: var(--surface-2);
  box-shadow: inset 0 1px 0 var(--tab-specular);
}
.dl-hdr {
  display: flex; align-items: center; justify-content: space-between;
  height: 44px; padding: 0 10px 0 14px; border-bottom: 1px solid var(--divider);
  background: var(--surface-2); flex-shrink: 0;
}
.dl-title { display: flex; align-items: center; gap: 7px; font-size: 13px; font-weight: 700; color: var(--text); }
.dl-title-ico { color: var(--accent); display: inline-flex; }
.dl-hdr-acts { display: flex; align-items: center; gap: 6px; }
.dl-hbtn {
  display: inline-flex; align-items: center; gap: 5px; height: 28px; padding: 0 10px;
  border-radius: 999px; font-size: 11.5px; font-weight: 500; color: var(--text-2);
  transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out);
}
.dl-hbtn:hover { background: var(--hover); color: var(--text); }
.dl-hbtn:active { transform: scale(0.94); }
.dl-list { flex: 1; min-height: 0; overflow-y: auto; padding: 7px; }
.dl-row {
  display: flex; align-items: center; gap: 10px; min-height: 54px;
  padding: 8px 10px; border-radius: 9px; border: 1px solid transparent;
  transition: background 70ms ease, border-color 70ms ease, transform 70ms var(--ease-out);
}
.dl-row:hover { background: var(--surface); border-color: var(--border); box-shadow: var(--shadow-xs); transform: translateY(-1px); }
.dl-row:active { background: var(--press); transform: scale(0.99); }
.dl-ico {
  width: 32px; height: 32px; border-radius: 8px;
  display: flex; align-items: center; justify-content: center;
  background: var(--surface-3); color: var(--text-2); flex-shrink: 0;
}
.dl-ico.prog { background: var(--accent-bg); color: var(--accent); animation: rb-pulse 1.2s ease-in-out infinite; }
.dl-ico.done { background: var(--green-bg); color: var(--green); }
.dl-ico.fail { background: var(--danger-bg); color: var(--danger); }
.dl-ico.block { background: var(--amber-bg); color: var(--amber); }
.dl-body { flex: 1; min-width: 0; display: flex; flex-direction: column; gap: 2px; }
.dl-name { font-size: 12.5px; font-weight: 600; color: var(--text); white-space: nowrap; overflow: hidden; }
.dl-meta { font-size: 11px; color: var(--text-2); white-space: nowrap; overflow: hidden; }
.dl-meta.done { color: var(--green-text); }
.dl-meta.fail { color: var(--danger); }
.dl-meta.block { color: var(--amber-text); }
.dl-acts { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
.dl-abtn {
  display: inline-flex; align-items: center; justify-content: center; gap: 5px;
  height: 28px; padding: 0 11px; border-radius: 999px;
  border: 1px solid var(--border); background: var(--surface);
  font-size: 11.5px; font-weight: 600; color: var(--text);
  transition: background 70ms ease, border-color 70ms ease, color 70ms ease, transform 70ms var(--ease-out);
}
.dl-abtn:hover { background: var(--ink); border-color: var(--ink); color: var(--ink-fg); }
.dl-abtn:active { background: var(--press); transform: scale(0.94); }
.dl-abtn.icon { width: 28px; padding: 0; color: var(--text-2); }
.dl-empty {
  display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 7px;
  padding: 22px 16px; text-align: center; color: var(--text-3); font-size: 12.5px;
}
.dl-empty-ico {
  width: 38px; height: 38px; border-radius: 19px;
  display: flex; align-items: center; justify-content: center;
  background: var(--surface-3); color: var(--text-2);
}
.dl-empty-sub { font-size: 11.5px; opacity: 0.85; }
.dl-ftr {
  display: flex; align-items: center; justify-content: space-between;
  height: 38px; padding: 0 12px; border-top: 1px solid var(--divider);
  background: var(--surface-2); font-size: 11.5px; color: var(--text-2); flex-shrink: 0;
}
.dl-flink { display: inline-flex; align-items: center; gap: 5px; padding: 4px 8px; border-radius: 7px; font-weight: 500; }
.dl-flink:hover { background: var(--hover); color: var(--text); }
"#;

pub fn render_downloads_popup_html(items: &[DownloadItem]) -> String {
    let mut h = String::with_capacity(4096 + items.len() * 420);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(DOWNLOADS_CSS);
    let count_badge = if items.is_empty() {
        String::new()
    } else {
        format!(r#" <span class="num">({})</span>"#, items.len())
    };
    let clear_btn = if items.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="dl-hbtn" data-action="dl-clear">{}<span>⟦지우기⟧</span></div>"#,
            svg(Icon::Trash, 12)
        )
    };
    let _ = write!(
        h,
        r#"</style></head><body><div class="dl-shell">
<div class="dl-hdr">
  <div class="dl-title"><span class="dl-title-ico">{dl_ico}</span><span>⟦다운로드⟧{count_badge}</span></div>
  <div class="dl-hdr-acts">{clear_btn}<div class="dl-hbtn" data-action="dl-close" title="⟦닫기⟧">{close_ico}</div></div>
</div>
<div class="dl-list">"#,
        dl_ico = svg(Icon::Download, 14),
        close_ico = svg(Icon::Close, 12),
    );
    if items.is_empty() {
        let _ = write!(
            h,
            r#"<div class="dl-empty"><div class="dl-empty-ico">{}</div><div>⟦최근 다운로드한 파일이 없습니다.⟧</div><div class="dl-empty-sub">⟦파일을 다운로드하면 상태와 저장 위치가 여기에 표시됩니다.⟧</div></div>"#,
            svg(Icon::Download, 18),
        );
    } else {
        let folder_ico = svg(Icon::Folder, 12);
        for item in items {
            let host = short_host(&item.url);
            let ago = format_relative_time(item.started_at);
            let (ico_cls, ico_svg, meta_cls, meta_text) = match item.status {
                DownloadStatus::InProgress => (
                    "dl-ico prog",
                    svg(Icon::Download, 15),
                    "dl-meta",
                    if host.is_empty() {
                        tr!("다운로드 중…").to_string()
                    } else {
                        tr!("다운로드 중… · {host}", host = host)
                    },
                ),
                DownloadStatus::Completed => {
                    let sz = item
                        .size_bytes
                        .map(|b| format!(" · {}", format_file_size(b)))
                        .unwrap_or_default();
                    (
                        "dl-ico done",
                        svg(Icon::Check, 15),
                        "dl-meta done num",
                        tr!("완료{sz} · {ago}", sz = sz, ago = ago),
                    )
                }
                DownloadStatus::Failed => (
                    "dl-ico fail",
                    svg(Icon::AlertTriangle, 15),
                    "dl-meta fail",
                    if host.is_empty() {
                        tr!("저장 실패 · {ago}", ago = ago)
                    } else {
                        tr!("저장 실패 · {host}", host = host)
                    },
                ),
                DownloadStatus::Blocked => (
                    "dl-ico block",
                    svg(Icon::ShieldCheck, 15),
                    "dl-meta block",
                    if host.is_empty() {
                        tr!("보안상 차단됨 (실행 파일)").to_string()
                    } else {
                        tr!("보안상 차단됨 (실행 파일) · {host}", host = host)
                    },
                ),
            };
            let acts = if item.status == DownloadStatus::Completed && item.path.is_some() {
                format!(
                    r#"<div class="dl-acts"><div class="dl-abtn" data-action="dl-open:{}">⟦열기⟧</div><div class="dl-abtn icon" data-action="dl-reveal:{}" title="⟦폴더에서 보기⟧">{folder_ico}</div></div>"#,
                    item.id, item.id
                )
            } else {
                String::new()
            };
            let _ = write!(
                h,
                r#"<div class="dl-row"><div class="{ico_cls}">{ico_svg}</div><div class="dl-body"><div class="dl-name">{name}</div><div class="{meta_cls}">{meta}</div></div>{acts}</div>"#,
                name = html_escape(&truncate_chars(&item.filename, 34)),
                meta = html_escape(&meta_text),
            );
        }
    }
    let _ = write!(
        h,
        r#"</div>
<div class="dl-ftr">
  <div class="dl-flink" data-action="dl-folder">{folder}<span>⟦다운로드 폴더 열기⟧</span></div>
  <span><kbd>{dl_kbd}</kbd></span>
</div>
</div></body></html>"#,
        folder = svg(Icon::Folder, 13),
        dl_kbd = if cfg!(target_os = "macos") { "⌘J" } else { "Ctrl+J" },
    );
    crate::i18n::localize(&h)
}

// ── Settings Flyout (Titlebar Gear Button) ──

pub const SETTINGS_POPUP_WIDTH: u32 = 376;

pub struct SettingsPopupState<'a> {
    pub theme: crate::prefs::ThemePreference,
    pub search_engine: crate::prefs::SearchEngine,
    pub mcp_enabled: bool,
    pub ai_translate: bool,
    pub lang: crate::i18n::Lang,
    pub show_bookmarks_bar: bool,
    pub filter_enabled: bool,
    pub blocked_count: usize,
    pub https_only: bool,
    pub is_web_page: bool,
    pub translated: bool,
    pub popup_allowed: bool,
    pub js_mode: bool,
    pub working_set_mb: f64,
    pub sleeping_count: usize,
    /// Action id of the switch just flipped (`"toggle-bm-bar"` etc.) so only it animates.
    pub toggled_action: Option<&'a str>,
    pub update_version: Option<&'a str>,
    pub sync_configured: bool,
    pub sync_signed_in: bool,
}

pub fn settings_popup_height(sync_configured: bool, has_update: bool) -> u32 {
    // header(40) + body_pad(20) + gaps(50) + quick(32) + appear(86) + search(50) + page(118) + privacy(182) + data(92) + footer(36) + border(2)
    let base = 708;
    base + if sync_configured { 66 } else { 0 } + if has_update { 36 } else { 0 }
}

const SETTINGS_CSS: &str = r#"
html, body { width: 100%; height: 100%; overflow: hidden; background: var(--surface); user-select: none; }
.set-shell {
  display: flex; flex-direction: column; width: 100%; height: 100%;
  border: 1px solid var(--border-strong); background: var(--surface-2);
  box-shadow: inset 0 1px 0 var(--tab-specular);
}
.set-hdr {
  display: flex; align-items: center; justify-content: space-between;
  height: 40px; padding: 0 10px 0 14px; border-bottom: 1px solid var(--divider);
  background: var(--surface); flex-shrink: 0;
}
.set-title { display: flex; align-items: center; gap: 7px; font-size: 13px; font-weight: 700; color: var(--text); }
.set-title-ico { color: var(--accent); display: inline-flex; }
.set-ver {
  font-size: 10.5px; font-weight: 600; color: var(--text-3);
  padding: 1px 6px; border-radius: 999px; background: var(--surface-3);
}
.set-close {
  display: flex; align-items: center; justify-content: center;
  width: 28px; height: 28px; border-radius: 999px; color: var(--text-2);
  transition: background 70ms ease, color 70ms ease, transform 70ms var(--ease-out);
}
.set-close:hover { background: var(--hover); color: var(--text); }
.set-close:active { transform: scale(0.9); }
.set-body { flex: 1; min-height: 0; overflow-y: auto; padding: 10px 14px; display: flex; flex-direction: column; gap: 10px; background: var(--surface-2); }
.set-sec { display: flex; flex-direction: column; gap: 6px; }
.set-lbl { font-size: 11px; font-weight: 600; color: var(--text-3); padding: 0 2px; letter-spacing: 0.015em; }
.quick-bar { display: flex; gap: 6px; }
.qbtn {
  flex: 1; display: inline-flex; align-items: center; justify-content: center; gap: 5px;
  height: 32px; padding: 0 8px; border-radius: 9px;
  border: 1px solid var(--border); background: var(--surface);
  box-shadow: var(--shadow-xs);
  font-size: 11.5px; font-weight: 600; color: var(--text); white-space: nowrap;
  transition: background 80ms ease, border-color 80ms ease, box-shadow 90ms ease, transform 80ms var(--ease-out);
}
.qbtn:hover { background: var(--surface); border-color: var(--border-strong); box-shadow: var(--shadow-sm); transform: translateY(-1px); }
.qbtn:hover .svg-ico { color: var(--accent); }
.qbtn:active { transform: scale(0.96); box-shadow: none; }
.seg-bar {
  display: flex; gap: 3px; padding: 2px; border-radius: 9px;
  background: var(--surface-3); border: 1px solid var(--divider);
}
.seg-opt {
  flex: 1; display: inline-flex; align-items: center; justify-content: center; gap: 5px;
  height: 26px; border-radius: 7px; font-size: 11.5px; font-weight: 600; color: var(--text-2);
  transition: background 90ms ease, color 80ms ease, box-shadow 90ms ease, transform 70ms var(--ease-out);
}
.seg-opt:hover { color: var(--text); }
.seg-opt:active { transform: scale(0.96); }
.seg-opt.on { background: var(--surface); color: var(--text); box-shadow: var(--shadow-xs); }
.seg-opt.on .svg-ico { color: var(--accent); }
.lang-row { display: flex; gap: 5px; }
.lang-chip {
  flex: 1; display: inline-flex; align-items: center; justify-content: center;
  height: 28px; padding: 0 8px; border-radius: 8px;
  border: 1px solid var(--border); background: var(--surface);
  font-size: 11.5px; font-weight: 500; color: var(--text-2); white-space: nowrap;
  transition: background 80ms ease, color 80ms ease, border-color 80ms ease, transform 70ms var(--ease-out);
}
.lang-chip:hover { background: var(--hover); color: var(--text); border-color: var(--border-strong); }
.lang-chip:active { transform: scale(0.96); }
.lang-chip.on { background: var(--ink); border-color: var(--ink); color: var(--ink-fg); font-weight: 600; box-shadow: var(--shadow-xs); }
.tg-list {
  display: flex; flex-direction: column; border-radius: 10px;
  border: 1px solid var(--border); background: var(--surface); overflow: hidden;
  box-shadow: var(--shadow-xs);
}
.tg-row {
  display: flex; align-items: center; justify-content: space-between; gap: 10px;
  height: 32px; padding: 0 12px; border-bottom: 1px solid var(--divider);
  font-size: 12px; color: var(--text);
  transition: background 75ms ease, opacity 75ms ease;
}
.tg-row:last-child { border-bottom: none; }
.tg-row:hover { background: var(--hover); }
.tg-row:hover .tg-ico { color: var(--accent); }
.tg-row.off { opacity: 0.45; }
.tg-row.off:hover { background: transparent; }
.tg-row.off:hover .tg-ico { color: var(--text-2); }
.tg-l { display: flex; align-items: center; gap: 7px; min-width: 0; flex: 1; }
.tg-r { display: flex; align-items: center; gap: 6px; flex-shrink: 0; }
.tg-ico { color: var(--text-2); display: inline-flex; flex-shrink: 0; transition: color 80ms ease; }
.tg-badge {
  font-size: 10.5px; font-weight: 600; padding: 1px 6px; border-radius: 999px;
  background: var(--surface-3); color: var(--text-2); white-space: nowrap;
}
@keyframes rb-sw-on { from { transform: translateX(0); } to { transform: translateX(14px); } }
@keyframes rb-sw-off { from { transform: translateX(14px); } to { transform: translateX(0); } }
.sw {
  position: relative; width: 32px; height: 18px; border-radius: 999px;
  background: var(--surface-3); border: 1px solid var(--border-strong); flex-shrink: 0;
  transition: background 110ms ease, border-color 110ms ease, box-shadow 110ms ease;
}
.sw-knob {
  position: absolute; top: 2px; left: 2px; width: 12px; height: 12px;
  border-radius: 999px; background: var(--text-3);
  box-shadow: 0 1px 2px rgba(0, 0, 0, 0.16);
}
.sw.on { background: var(--accent); border-color: var(--accent); }
.sw.on .sw-knob { transform: translateX(14px); background: #ffffff; }
.sw.on.anim .sw-knob { animation: rb-sw-on 140ms var(--ease-out) both; }
.sw.anim:not(.on) .sw-knob { animation: rb-sw-off 140ms var(--ease-out) both; }
.act-grid { display: flex; flex-direction: column; gap: 6px; }
.act-pair { display: flex; gap: 6px; }
.act-row {
  flex: 1; display: flex; align-items: center; justify-content: space-between; gap: 6px;
  height: 32px; padding: 0 11px; border-radius: 8px;
  border: 1px solid var(--border); background: var(--surface);
  box-shadow: var(--shadow-xs);
  font-size: 11.5px; font-weight: 500; color: var(--text); white-space: nowrap;
  transition: background 80ms ease, border-color 80ms ease, box-shadow 90ms ease, transform 80ms var(--ease-out);
}
.act-row:hover { background: var(--surface); border-color: var(--border-strong); box-shadow: var(--shadow-sm); transform: translateY(-1px); }
.act-row:hover .svg-ico { color: var(--accent); }
.act-row:active { transform: scale(0.98); box-shadow: none; }
.act-row.primary { background: var(--accent-bg); border-color: var(--accent); color: var(--accent-text); font-weight: 600; }
.act-l { display: flex; align-items: center; gap: 6px; }
.act-badge { font-size: 10.5px; color: var(--text-2); padding: 1px 6px; border-radius: 999px; background: var(--surface-3); }
.sync-btns { display: flex; gap: 6px; }
.sync-btn {
  flex: 1; display: inline-flex; align-items: center; justify-content: center; gap: 6px;
  height: 32px; border-radius: 8px; border: 1px solid var(--border); background: var(--surface);
  box-shadow: var(--shadow-xs);
  font-size: 11.5px; font-weight: 600; color: var(--text);
  transition: background 80ms ease, border-color 80ms ease, box-shadow 90ms ease, transform 80ms var(--ease-out);
}
.sync-btn:hover { background: var(--surface); border-color: var(--border-strong); box-shadow: var(--shadow-sm); transform: translateY(-1px); }
.sync-btn:active { transform: scale(0.96); box-shadow: none; }
.set-ftr {
  display: flex; align-items: center; justify-content: space-between;
  height: 36px; padding: 0 14px; border-top: 1px solid var(--divider);
  background: var(--surface); font-size: 11.5px; color: var(--text-2); flex-shrink: 0;
  transition: background 80ms ease, color 80ms ease;
}
.set-ftr:hover { background: var(--hover); color: var(--text); }
.set-ftr:hover .svg-ico { color: var(--accent); }
.set-flink { display: inline-flex; align-items: center; gap: 6px; font-weight: 600; }
"#;

pub fn render_settings_popup_html(s: &SettingsPopupState<'_>) -> String {
    use crate::prefs::ThemePreference;
    let mut h = String::with_capacity(7168);
    h.push_str("<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>");
    h.push_str(THEME_CSS);
    h.push_str(SETTINGS_CSS);

    let toggle = |key: &str, on: bool| -> &'static str {
        let anim = s.toggled_action == Some(key);
        match (on, anim) {
            (true, true) => r#"<span class="sw on anim"><span class="sw-knob"></span></span>"#,
            (true, false) => r#"<span class="sw on"><span class="sw-knob"></span></span>"#,
            (false, true) => r#"<span class="sw anim"><span class="sw-knob"></span></span>"#,
            (false, false) => r#"<span class="sw"><span class="sw-knob"></span></span>"#,
        }
    };
    let theme_btn = |pref: ThemePreference, id: &str, icon: Icon, label: &str| {
        let cls = if s.theme == pref { "seg-opt on" } else { "seg-opt" };
        format!(
            r#"<div class="{cls}" data-action="set:theme:{id}">{}<span>{label}</span></div>"#,
            svg(icon, 12)
        )
    };
    let mut langs_html = String::new();
    for l in crate::i18n::Lang::ALL {
        let cls = if s.lang == l { "lang-chip on" } else { "lang-chip" };
        let _ = write!(
            langs_html,
            r#"<div class="{cls}" data-action="set:lang:{}">{}</div>"#,
            l.code(),
            l.native_name(),
        );
    }
    let mut engines_html = String::new();
    for e in crate::prefs::SearchEngine::ALL {
        let cls = if s.search_engine == e {
            "lang-chip on"
        } else {
            "lang-chip"
        };
        let _ = write!(
            engines_html,
            r#"<div class="{cls}" data-action="set:search-engine:{}">{}</div>"#,
            e.id(),
            e.label(),
        );
    }

    let tr_label = if s.translated {
        tr!("원문 보기")
    } else {
        tr!("이 페이지 번역")
    };
    let tr_row = if s.is_web_page {
        format!(
            r#"<div class="tg-row" data-action="set:translate"><span class="tg-l"><span class="tg-ico">{}</span><span>{tr_label}</span></span><span class="tg-r"><kbd>Alt+T</kbd></span></div>"#,
            svg(Icon::Translate, 13),
        )
    } else {
        format!(
            r#"<div class="tg-row off"><span class="tg-l"><span class="tg-ico">{}</span><span>{tr_label}</span></span><span class="tg-r"><kbd>Alt+T</kbd></span></div>"#,
            svg(Icon::Translate, 13),
        )
    };
    let js_row = if s.is_web_page {
        format!(
            r#"<div class="tg-row" data-action="set:toggle-js"><span class="tg-l"><span class="tg-ico">{}</span><span>⟦JS 호환 모드⟧</span></span>{}</div>"#,
            svg(Icon::Code, 13),
            toggle("toggle-js", s.js_mode),
        )
    } else {
        format!(
            r#"<div class="tg-row off"><span class="tg-l"><span class="tg-ico">{}</span><span>⟦JS 호환 모드⟧</span></span>{}</div>"#,
            svg(Icon::Code, 13),
            toggle("", false),
        )
    };
    let popup_row = if s.is_web_page {
        format!(
            r#"<div class="tg-row" data-action="set:toggle-popups"><span class="tg-l"><span class="tg-ico">{}</span><span>⟦이 사이트 팝업 허용⟧</span></span>{}</div>"#,
            svg(Icon::ExternalLink, 13),
            toggle("toggle-popups", s.popup_allowed),
        )
    } else {
        format!(
            r#"<div class="tg-row off"><span class="tg-l"><span class="tg-ico">{}</span><span>⟦이 사이트 팝업 허용⟧</span></span>{}</div>"#,
            svg(Icon::ExternalLink, 13),
            toggle("", false),
        )
    };

    let blocked_badge = if s.filter_enabled {
        format!(
            r#"<span class="tg-badge num">{}</span>"#,
            tr!("{n}개 차단", n = s.blocked_count)
        )
    } else {
        String::new()
    };
    let ram_badge = if s.sleeping_count > 0 {
        format!("{:.0} MB · {}", s.working_set_mb, tr!("{n}절전", n = s.sleeping_count))
    } else {
        format!("{:.0} MB", s.working_set_mb)
    };

    let data_actions = match s.update_version {
        Some(ver) => format!(
            r#"<div class="act-row primary" data-action="set:apply-update"><span class="act-l">{dl_ico}<span>⟦업데이트 설치⟧</span></span><span class="act-badge num">{ver}</span></div>
      <div class="act-pair"><div class="act-row" data-action="set:sync-chrome"><span class="act-l">{imp_ico}<span>⟦Chrome에서 가져오기⟧</span></span></div></div>"#,
            dl_ico = svg(Icon::Download, 13),
            ver = html_escape(ver),
            imp_ico = svg(Icon::Bookmark, 12),
        ),
        None => format!(
            r#"<div class="act-pair"><div class="act-row" data-action="set:sync-chrome"><span class="act-l">{imp_ico}<span>⟦Chrome에서 가져오기⟧</span></span></div><div class="act-row" data-action="set:check-updates"><span class="act-l">{upd_ico}<span>⟦업데이트 확인⟧</span></span></div></div>"#,
            imp_ico = svg(Icon::Bookmark, 12),
            upd_ico = svg(Icon::Reload, 12),
        ),
    };

    let sync_sec = if s.sync_configured {
        let btns = if s.sync_signed_in {
            r#"<div class="sync-btns"><div class="sync-btn" data-action="set:bookmark-sync-now">⟦동기화⟧</div><div class="sync-btn" data-action="set:bookmark-sync-merge">⟦합치기⟧</div><div class="sync-btn" data-action="set:bookmark-sync-logout">⟦로그아웃⟧</div></div>"#
        } else {
            r#"<div class="sync-btns"><div class="sync-btn" data-action="set:bookmark-sync-login">⟦로그인⟧</div></div>"#
        };
        format!(r#"<div class="set-sec"><span class="set-lbl">⟦북마크 동기화⟧</span>{btns}</div>"#)
    } else {
        String::new()
    };

    let palette_kbd = if cfg!(target_os = "macos") { "⌘K" } else { "Ctrl+K" };

    let _ = write!(
        h,
        r#"</style></head><body><div class="set-shell">
<div class="set-hdr">
  <div class="set-title"><span class="set-title-ico">{gear}</span><span>⟦설정⟧</span><span class="set-ver num">v{ver}</span></div>
  <div class="set-close" data-action="set:close" title="⟦닫기⟧">{close}</div>
</div>
<div class="set-body">
  <div class="quick-bar">
    <div class="qbtn" data-action="set:nav:rust://history">{hist_ico}<span>⟦방문 기록⟧</span></div>
    <div class="qbtn" data-action="set:nav:rust://reading-list">{rl_ico}<span>⟦읽기 목록⟧</span></div>
    <div class="qbtn" data-action="set:new-incognito">{incog_ico}<span>⟦시크릿⟧</span></div>
    <div class="qbtn" data-action="set:toggle-fullscreen">{fs_ico}<span>⟦전체화면⟧</span></div>
  </div>
  <div class="set-sec">
    <span class="set-lbl">⟦테마⟧</span>
    <div class="seg-bar">{t_sys}{t_light}{t_dark}</div>
    <div class="lang-row">{langs_html}</div>
  </div>
  <div class="set-sec">
    <span class="set-lbl">⟦검색 엔진⟧</span>
    <div class="lang-row">{engines_html}</div>
  </div>
  <div class="set-sec">
    <span class="set-lbl">⟦현재 페이지⟧</span>
    <div class="tg-list">{tr_row}{js_row}{popup_row}</div>
  </div>
  <div class="set-sec">
    <span class="set-lbl">⟦개인정보 및 화면⟧</span>
    <div class="tg-list">
      <div class="tg-row" data-action="set:toggle-bm-bar"><span class="tg-l"><span class="tg-ico">{bar_ico}</span><span>⟦북마크 바⟧</span></span>{sw_bm}</div>
      <div class="tg-row" data-action="set:toggle-filter"><span class="tg-l"><span class="tg-ico">{sh_ico}</span><span>⟦트래커·광고 차단⟧</span></span><span class="tg-r">{blocked_badge}{sw_flt}</span></div>
      <div class="tg-row" data-action="set:toggle-https-only"><span class="tg-l"><span class="tg-ico">{lk_ico}</span><span>⟦HTTPS-Only 모드⟧</span></span>{sw_https}</div>
      <div class="tg-row" data-action="set:toggle-mcp"><span class="tg-l"><span class="tg-ico">{mcp_ico}</span><span>⟦에이전트 제어 (MCP)⟧</span></span>{sw_mcp}</div>
      <div class="tg-row" data-action="set:toggle-ai-translate"><span class="tg-l"><span class="tg-ico">{aitr_ico}</span><span>⟦AI 번역 (Haiku)⟧</span></span>{sw_aitr}</div>
    </div>
  </div>
  <div class="set-sec">
    <span class="set-lbl">⟦데이터 및 관리⟧</span>
    <div class="act-grid">
      <div class="act-pair"><div class="act-row" data-action="set:trim-memory"><span class="act-l">{cpu_ico}<span>⟦메모리 회수⟧</span></span><span class="act-badge num">{ram_badge}</span></div><div class="act-row" data-action="set:open-clear-data"><span class="act-l">{trash_ico}<span>⟦기록 삭제⟧</span></span></div></div>
      {data_actions}
    </div>
  </div>
  {sync_sec}
</div>
<div class="set-ftr" data-action="set:open-palette">
  <span class="set-flink">{cmd_ico}<span>⟦빠른 명령·검색 열기⟧</span></span>
  <kbd>{palette_kbd}</kbd>
</div>
</div></body></html>"#,
        gear = svg(Icon::Settings, 14),
        ver = env!("CARGO_PKG_VERSION"),
        close = svg(Icon::Close, 13),
        hist_ico = svg(Icon::History, 12),
        rl_ico = svg(Icon::ReadingList, 12),
        incog_ico = svg(Icon::Incognito, 12),
        fs_ico = svg(Icon::Fullscreen, 12),
        trash_ico = svg(Icon::Trash, 12),
        t_sys = theme_btn(ThemePreference::System, "system", Icon::Monitor, tr!("시스템")),
        t_light = theme_btn(ThemePreference::Light, "light", Icon::Sun, tr!("라이트")),
        t_dark = theme_btn(ThemePreference::Dark, "dark", Icon::Moon, tr!("다크")),
        bar_ico = svg(Icon::PanelTop, 13),
        sh_ico = svg(
            if s.filter_enabled {
                Icon::ShieldCheck
            } else {
                Icon::ShieldOff
            },
            13,
        ),
        lk_ico = svg(Icon::Lock, 13),
        sw_bm = toggle("toggle-bm-bar", s.show_bookmarks_bar),
        sw_flt = toggle("toggle-filter", s.filter_enabled),
        sw_https = toggle("toggle-https-only", s.https_only),
        mcp_ico = svg(Icon::Command, 13),
        sw_mcp = toggle("toggle-mcp", s.mcp_enabled),
        aitr_ico = svg(Icon::Translate, 13),
        sw_aitr = toggle("toggle-ai-translate", s.ai_translate),
        cpu_ico = svg(Icon::Cpu, 13),
        cmd_ico = svg(Icon::Command, 13),
    );
    crate::i18n::localize(&h)
}
