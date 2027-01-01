use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentAction {
    Navigate {
        url: String,
    },
    Click {
        target: usize,
    },
    ClickText {
        text: String,
    },
    Type {
        target: usize,
        text: String,
        submit: bool,
        clear: bool,
    },
    Select {
        target: usize,
        value: String,
    },
    Hover {
        target: usize,
    },
    Press {
        key: String,
    },
    Scroll {
        direction: String,
        amount: i32,
        target: Option<usize>,
    },
    OpenTab {
        url: String,
    },
    SwitchTab {
        tab: usize,
    },
    CloseTab {
        tab: usize,
    },
    Extract {
        kind: String,
        copy: bool,
        /// Where to continue in a long result (characters).
        offset: usize,
    },
    /// Web search in the current tab.
    WebSearch {
        query: String,
    },
    /// An action the app could not read: fails with its text, so the model can correct it.
    Invalid {
        raw: String,
    },
    Back,
    Forward,
    Reload,
    Wait {
        ms: u64,
    },
    WaitFor {
        text: String,
        timeout_ms: u64,
    },
    Done {
        summary: String,
    },
    // ── Data tools: their result text is handed to the next round ([EXTRACTED DATA]) ──
    /// Find text on the page, scroll to the first hit, return count + snippets.
    FindInPage {
        text: String,
    },
    /// Read another tab's text without switching to it.
    ReadTab {
        tab: usize,
    },
    /// Show a page of the open PDF and return its text.
    PdfPage {
        page: u32,
    },
    /// Search the whole open PDF; jump to the first hit.
    PdfSearch {
        text: String,
    },
    /// Fill several fields at once (never submits).
    FillForm {
        fields: Vec<(usize, String)>,
    },
    BookmarksSearch {
        query: String,
    },
    BookmarkAdd {
        url: String,
        title: String,
        note: String,
    },
    BookmarkUpdate {
        url: String,
        title: Option<String>,
        note: Option<String>,
    },
    BookmarkDelete {
        url: String,
    },
    GetSettings,
    SetSettings {
        patch: serde_json::Map<String, Value>,
    },
    HistorySearch {
        query: String,
    },
    /// Citation for the current page: `apa` | `ieee` | `mla` | `slide`.
    Cite {
        style: String,
    },
    /// Wait until the page stops loading resources.
    WaitForNetworkIdle {
        timeout_ms: u64,
    },
    /// Capture the visible page as an image for the next round (vision-capable providers).
    Screenshot,
    /// Read a local file on the user's PC (always requires explicit confirmation).
    ReadFile {
        path: String,
    },
    /// Write or append organized content to a local file (always requires explicit confirmation).
    WriteFile {
        path: String,
        content: String,
        append: bool,
    },
    /// Run a local terminal command (always requires explicit confirmation).
    RunCommand {
        command: String,
        cwd: Option<String>,
        timeout_secs: u64,
    },
}

/// Short chit-chat with no task word: answered as plain chat even in control mode, so "하이"
/// does not trigger a page snapshot. ponytail: length + keyword heuristic; the model still
/// answers without actions for anything longer that needs none.
pub fn is_small_talk(text: &str) -> bool {
    const TASK: &[&str] = &[
        "요약",
        "정리",
        "번역",
        "찾",
        "검색",
        "열어",
        "열기",
        "눌러",
        "클릭",
        "이동",
        "가줘",
        "입력",
        "써줘",
        "채워",
        "추출",
        "복사",
        "비교",
        "읽어",
        "스크롤",
        "다운",
        "저장",
        "닫아",
        "파일",
        "터미널",
        "명령",
        "탭",
        "페이지",
        "pdf",
        "표",
        "링크",
        "줘",
        "확인",
        "로그인",
        "예약",
        "주문",
        "구매",
        "보내",
        "삭제",
        "click",
        "open",
        "search",
        "find",
        "go ",
        "summar",
        "translate",
        "file",
        "save",
        "write",
        "read",
        "run",
    ];
    let t = text.trim().to_lowercase();
    t.chars().count() <= 12 && !TASK.iter().any(|k| t.contains(k))
}

/// `요소 [10] 클릭` + the element's visible label → `"다음 페이지" 클릭`, so the action log
/// (shown to the user and fed back to the model) says what was actually clicked.
pub fn label_action_desc(desc: &str, label: &str) -> String {
    let label = label.trim();
    if label.is_empty() {
        return desc.to_string();
    }
    match desc.strip_prefix(tr!("요소 [")).and_then(|r| r.split_once(']')) {
        Some((id, rest)) => format!("\"{label}\"[{id}]{rest}"),
        None => format!("{desc} · \"{label}\""),
    }
}

impl AgentAction {
    /// Short tool-style name for the activity cards (`click`, `type`, …).
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Navigate { .. } => "navigate",
            Self::Click { .. } | Self::ClickText { .. } => "click",
            Self::Type { .. } => "type",
            Self::Select { .. } => "select",
            Self::Hover { .. } => "hover",
            Self::Press { .. } => "press",
            Self::Scroll { .. } => "scroll",
            Self::OpenTab { .. } => "open_tab",
            Self::SwitchTab { .. } => "switch_tab",
            Self::CloseTab { .. } => "close_tab",
            Self::Extract { .. } => "extract",
            Self::WebSearch { .. } => "web_search",
            Self::Invalid { .. } => "invalid",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Reload => "reload",
            Self::Wait { .. } | Self::WaitFor { .. } => "wait",
            Self::Done { .. } => "done",
            Self::FindInPage { .. } => "find_in_page",
            Self::ReadTab { .. } => "read_tab",
            Self::PdfPage { .. } => "pdf_page",
            Self::PdfSearch { .. } => "pdf_search",
            Self::FillForm { .. } => "fill_form",
            Self::BookmarksSearch { .. } => "bookmarks_search",
            Self::BookmarkAdd { .. } => "add_bookmark",
            Self::BookmarkUpdate { .. } => "update_bookmark",
            Self::BookmarkDelete { .. } => "delete_bookmark",
            Self::GetSettings => "get_settings",
            Self::SetSettings { .. } => "update_settings",
            Self::HistorySearch { .. } => "history_search",
            Self::Cite { .. } => "cite",
            Self::WaitForNetworkIdle { .. } => "wait_for_network_idle",
            Self::Screenshot => "screenshot",
            Self::ReadFile { .. } => "read_file",
            Self::WriteFile { .. } => "write_file",
            Self::RunCommand { .. } => "run_command",
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Navigate { url } => tr!("이동 → {url}", url = url.chars().take(42).collect::<String>()),
            Self::Click { target } => tr!("요소 [{target}] 클릭", target = target),
            Self::ClickText { text } => {
                tr!(
                    "\"{text}\" 텍스트 요소 클릭",
                    text = text.chars().take(24).collect::<String>()
                )
            }
            Self::Type {
                target, text, submit, ..
            } => {
                let preview: String = text.chars().take(24).collect();
                if *submit {
                    tr!(
                        "요소 [{target}]에 \"{preview}\" 입력 후 제출",
                        target = target,
                        preview = preview
                    )
                } else {
                    tr!(
                        "요소 [{target}]에 \"{preview}\" 입력",
                        target = target,
                        preview = preview
                    )
                }
            }
            Self::Select { target, value } => {
                let preview: String = value.chars().take(24).collect();
                tr!(
                    "요소 [{target}]에서 \"{preview}\" 선택",
                    target = target,
                    preview = preview
                )
            }
            Self::Hover { target } => tr!("요소 [{target}] 호버", target = target),
            Self::Press { key } => tr!("키 입력 ({key})", key = key),
            Self::Scroll { direction, .. } => tr!("스크롤 ({direction})", direction = direction),
            Self::OpenTab { url } => tr!("새 탭 열기 → {url}", url = url.chars().take(40).collect::<String>()),
            Self::SwitchTab { tab } => tr!("탭 [{tab}]으로 전환", tab = tab),
            Self::CloseTab { tab } => tr!("탭 [{tab}] 닫기", tab = tab),
            Self::WebSearch { query } => tr!("웹 검색: {q}", q = query.chars().take(24).collect::<String>()),
            Self::Invalid { raw } => tr!("알 수 없는 동작: {raw}", raw = raw),
            Self::Extract { kind, copy, .. } => {
                if *copy {
                    tr!("데이터 추출({kind}) 및 복사", kind = kind)
                } else {
                    tr!("데이터 추출({kind})", kind = kind)
                }
            }
            Self::Back => tr!("뒤로 가기").to_string(),
            Self::Forward => tr!("앞으로 가기").to_string(),
            Self::Reload => tr!("새로고침").to_string(),
            Self::Wait { ms } => tr!("{ms}ms 대기", ms = ms),
            Self::WaitFor { text, .. } => {
                tr!("\"{text}\" 표시 대기", text = text.chars().take(24).collect::<String>())
            }
            Self::Done { .. } => tr!("작업 완료").to_string(),
            Self::FindInPage { text } => tr!("\"{text}\" 찾기", text = text.chars().take(24).collect::<String>()),
            Self::ReadTab { tab } => tr!("탭 [{tab}] 읽기", tab = tab),
            Self::PdfPage { page } => tr!("PDF {page}쪽 읽기", page = page),
            Self::PdfSearch { text } => tr!(
                "PDF에서 \"{text}\" 검색",
                text = text.chars().take(24).collect::<String>()
            ),
            Self::FillForm { fields } => tr!("입력란 {n}개 채우기", n = fields.len()),
            Self::BookmarksSearch { query } => tr!("북마크 검색: {q}", q = query.chars().take(24).collect::<String>()),
            Self::BookmarkAdd { title, .. } => tr!("북마크 추가: {t}", t = title.chars().take(24).collect::<String>()),
            Self::BookmarkUpdate { url, .. } => tr!("북마크 수정: {u}", u = url.chars().take(28).collect::<String>()),
            Self::BookmarkDelete { url } => tr!("북마크 삭제: {u}", u = url.chars().take(28).collect::<String>()),
            Self::GetSettings => tr!("브라우저 설정 조회").to_string(),
            Self::SetSettings { .. } => tr!("브라우저 설정 변경").to_string(),
            Self::HistorySearch { query } => tr!("방문 기록 검색: {q}", q = query.chars().take(24).collect::<String>()),
            Self::Cite { style } => tr!("출처 인용문 ({style})", style = style),
            Self::WaitForNetworkIdle { .. } => tr!("로딩 완료 대기").to_string(),
            Self::Screenshot => tr!("화면 캡처").to_string(),
            Self::ReadFile { path } => tr!("파일 읽기: {path}", path = path.chars().take(48).collect::<String>()),
            Self::WriteFile { path, append: true, .. } => {
                tr!(
                    "파일 이어쓰기: {path}",
                    path = path.chars().take(48).collect::<String>()
                )
            }
            Self::WriteFile {
                path, append: false, ..
            } => tr!("파일 저장: {path}", path = path.chars().take(48).collect::<String>()),
            Self::RunCommand { command, .. } => {
                tr!("터미널 실행: {cmd}", cmd = command.chars().take(48).collect::<String>())
            }
        }
    }
}

/// Returns a minified JS helper call `hi(el)` that outlines `el` and flashes an "AI" badge.
/// Minified JS helper `hi(el)` that smoothly glides a dedicated Agent cursor (`#__rb-agent-cursor`)
/// along a subtle quadratic Bezier arc (distance-scaled duration, cubic ease-in-out, tip-aligned
/// hotspot, arrival press + ripple ring) and briefly outlines `el`. Uses `createElementNS` (no
/// `innerHTML`) so it also works under strict Trusted Types CSPs.
pub const AGENT_HIGHLIGHT_FN: &str = "function hi(el){try{el.scrollIntoView({block:'center',inline:'center'});var r=el.getBoundingClientRect();var tx=Math.max(6,Math.min(window.innerWidth-16,r.left+r.width/2));var ty=Math.max(6,Math.min(window.innerHeight-16,r.top+r.height/2));var doc=document;var root=doc.body||doc.documentElement;if(root){var c=doc.getElementById('__rb-agent-cursor');var sx,sy;if(!c){c=doc.createElement('div');c.id='__rb-agent-cursor';c.style.cssText='position:fixed;left:0;top:0;width:24px;height:24px;pointer-events:none;z-index:2147483647;transform-origin:4px 3px;will-change:transform,opacity;transition:opacity 200ms ease;opacity:0;';var svg=doc.createElementNS('http://www.w3.org/2000/svg','svg');svg.setAttribute('width','22');svg.setAttribute('height','22');svg.setAttribute('viewBox','0 0 24 24');svg.style.cssText='display:block;filter:drop-shadow(0 2px 5px rgba(0,0,0,0.28));';var path=doc.createElementNS('http://www.w3.org/2000/svg','path');path.setAttribute('d','M4 3l7.2 17 2.5-6.6L20.5 11z');path.setAttribute('fill','#2563eb');path.setAttribute('stroke','#ffffff');path.setAttribute('stroke-width','1.8');path.setAttribute('stroke-linejoin','round');svg.appendChild(path);c.appendChild(svg);var lbl=doc.createElement('span');lbl.textContent='AI';lbl.style.cssText='position:absolute;left:16px;top:15px;background:#2563eb;color:#fff;font:700 9.5px/13px system-ui,sans-serif;padding:0 5px;border-radius:999px;border:1px solid #fff;box-shadow:0 1px 4px rgba(0,0,0,0.22);';c.appendChild(lbl);root.appendChild(c);sx=Math.max(12,Math.min(window.innerWidth-20,tx+(tx>window.innerWidth*0.6?-90:90)));sy=Math.max(12,Math.min(window.innerHeight-20,ty+54));window.__rbCurPos={x:sx,y:sy};}else{var cp=window.__rbCurPos||{x:tx,y:ty};sx=cp.x;sy=cp.y;}if(window.__rbCurRaf)cancelAnimationFrame(window.__rbCurRaf);c.style.opacity='1';var dx=tx-sx,dy=ty-sy,dist=Math.hypot(dx,dy);var dur=Math.max(220,Math.min(540,Math.round(dist*0.72+160)));var arc=Math.min(64,dist*0.16);var nx=dist>1?-dy/dist:0,ny=dist>1?dx/dist:0;var side=((Math.round(sx+tx))&1)?1:-1;var cpx=(sx+tx)/2+nx*arc*side,cpy=(sy+ty)/2+ny*arc*side;var t0=performance.now();function pulse(){var rp=doc.createElement('div');rp.style.cssText='position:fixed;left:'+(tx-10)+'px;top:'+(ty-10)+'px;width:20px;height:20px;border-radius:999px;border:2px solid #2563eb;background:rgba(37,99,235,0.16);pointer-events:none;z-index:2147483646;transform:scale(0.55);opacity:0.85;transition:transform 420ms cubic-bezier(0.22,1,0.36,1),opacity 420ms ease;';root.appendChild(rp);requestAnimationFrame(function(){rp.style.transform='scale(2.1)';rp.style.opacity='0';});setTimeout(function(){try{rp.remove();}catch(e){}},460);c.style.transform='translate('+(tx-4)+'px,'+(ty-3)+'px) scale(0.84)';setTimeout(function(){try{c.style.transform='translate('+(tx-4)+'px,'+(ty-3)+'px) scale(1)';}catch(e){}},95);}function step(now){var t=Math.min(1,(now-t0)/dur);var u=t<0.5?4*t*t*t:1-Math.pow(-2*t+2,3)/2;var inv=1-u;var px=inv*inv*sx+2*inv*u*cpx+u*u*tx;var py=inv*inv*sy+2*inv*u*cpy+u*u*ty;window.__rbCurPos={x:px,y:py};c.style.transform='translate('+(px-4)+'px,'+(py-3)+'px) scale(1)';if(t<1){window.__rbCurRaf=requestAnimationFrame(step);}else{window.__rbCurRaf=0;pulse();}}window.__rbCurRaf=requestAnimationFrame(step);clearTimeout(window.__rbCurT);window.__rbCurT=setTimeout(function(){try{c.style.opacity='0';}catch(e){}},3600);}var p=el.style.outline;el.style.outline='2px solid #2563eb';setTimeout(function(){try{el.style.outline=p;}catch(e){}},720);}catch(e){}}";

/// Minified JS helper `fireClick(el)` dispatching full pointer + mouse + click events.
pub(super) const AGENT_CLICK_FN: &str = "function fireClick(el){var w=(el.ownerDocument&&el.ownerDocument.defaultView)||window;var r=el.getBoundingClientRect();var o={bubbles:true,cancelable:true,view:w,clientX:r.left+r.width/2,clientY:r.top+r.height/2};try{el.dispatchEvent(new w.PointerEvent('pointerdown',o));}catch(e){}try{el.dispatchEvent(new w.MouseEvent('mousedown',o));}catch(e){}if(typeof el.focus==='function')el.focus();try{el.dispatchEvent(new w.PointerEvent('pointerup',o));}catch(e){}try{el.dispatchEvent(new w.MouseEvent('mouseup',o));}catch(e){}el.click();}";

pub fn build_agent_action_js(action: &AgentAction) -> Option<String> {
    match action {
        AgentAction::Click { target } => Some(format!(
            r#"(function(){{try{{
  {AGENT_HIGHLIGHT_FN}
  {AGENT_CLICK_FN}
  var el=(window.__rbAid&&window.__rbAid[{target}])||document.querySelector('[data-rb-aid="{target}"]');
  if(!el)return JSON.stringify({{ok:false,msg:'⟦요소⟧ [{target}]⟦를 찾을 수 없습니다⟧'}});
  var prevExp=el.getAttribute('aria-expanded');var prevChk=el.checked;
  hi(el);fireClick(el);
  var extra='';
  if(el.checked!==undefined&&el.checked!==prevChk)extra=' checked='+el.checked;
  else if(prevExp!==null&&el.getAttribute('aria-expanded')!==prevExp)extra=' expanded='+el.getAttribute('aria-expanded');
  function lbl(el){{try{{return String(el.innerText||el.value||el.getAttribute('aria-label')||el.placeholder||el.title||el.name||'').replace(/\s+/g,' ').trim().slice(0,40);}}catch(e){{return '';}}}}
  return JSON.stringify({{ok:true,msg:'clicked [{target}]'+extra,label:lbl(el)}});
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
        )),
        AgentAction::ClickText { text } => {
            let text_js = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
            Some(format!(
                r#"(function(){{try{{
  {AGENT_HIGHLIGHT_FN}
  {AGENT_CLICK_FN}
  var want={text_js}.replace(/\s+/g,' ').trim().toLowerCase();
  if(!want)return JSON.stringify({{ok:false,msg:'⟦빈 텍스트입니다⟧'}});
  var exact=null,part=null;
  var sel='a,button,summary,label,[role="button"],[role="link"],[role="tab"],[role="menuitem"],[role="option"],input[type="submit"],input[type="button"],div,span,li';
  function search(doc,depth){{
    if(!doc||exact||depth>4)return;
    var list;try{{list=doc.querySelectorAll(sel);}}catch(e){{return;}}
    for(var i=0;i<list.length;i++){{
      var el=list[i];var tag=el.tagName;
      if((tag==='DIV'||tag==='SPAN'||tag==='LI')&&!el.getAttribute('role')){{
        var cs;try{{cs=getComputedStyle(el);}}catch(e){{continue;}}
        if(cs.cursor!=='pointer')continue;
      }}
      var cs2;try{{cs2=getComputedStyle(el);}}catch(e){{continue;}}
      if(cs2.display==='none'||cs2.visibility==='hidden'||parseFloat(cs2.opacity)===0)continue;
      var r=el.getBoundingClientRect();if(r.width<4||r.height<4)continue;
      var txt=String(el.innerText||el.value||el.getAttribute('aria-label')||el.title||'').replace(/\s+/g,' ').trim().toLowerCase();
      if(!txt)continue;
      if(txt===want){{exact=el;return;}}
      if(!part&&txt.indexOf(want)>=0&&txt.length<=80)part=el;
    }}
    var all;try{{all=doc.querySelectorAll('*');}}catch(e){{return;}}
    for(var k=0;k<all.length&&!exact;k++){{
      if(all[k].shadowRoot)search(all[k].shadowRoot,depth+1);
      if(all[k].tagName==='IFRAME'){{try{{if(all[k].contentDocument)search(all[k].contentDocument,depth+1);}}catch(e){{}}}}
    }}
  }}
  search(document,0);
  var hit=exact||part;
  if(!hit)return JSON.stringify({{ok:false,msg:'"'+want+'" ⟦요소를 찾을 수 없습니다⟧'}});
  hi(hit);fireClick(hit);
  return JSON.stringify({{ok:true,msg:'clicked text '+want}});
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
            ))
        }
        AgentAction::Type {
            target,
            text,
            submit,
            clear,
        } => {
            let text_js = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
            let submit_js = if *submit { "true" } else { "false" };
            let clear_js = if *clear { "true" } else { "false" };
            Some(format!(
                r#"(function(){{try{{
  {AGENT_HIGHLIGHT_FN}
  var el=(window.__rbAid&&window.__rbAid[{target}])||document.querySelector('[data-rb-aid="{target}"]');
  if(!el)return JSON.stringify({{ok:false,msg:'⟦요소⟧ [{target}]⟦를 찾을 수 없습니다⟧'}});
  hi(el);
  if(typeof el.focus==='function')el.focus();
  var doc=el.ownerDocument||document;
  var win=doc.defaultView||window;
  var val={text_js};
  if(el.isContentEditable){{
    el.click();
    if({clear_js}){{
      if(!doc.execCommand||!doc.execCommand('selectAll',false,null)||!doc.execCommand('insertText',false,val)){{
        el.textContent=val;
        el.dispatchEvent(new win.InputEvent('input',{{bubbles:true,data:val,inputType:'insertText'}}));
      }}
    }}else{{
      var appended=(el.textContent||'')+val;
      if(!doc.execCommand||!doc.execCommand('insertText',false,val)){{
        el.textContent=appended;
        el.dispatchEvent(new win.InputEvent('input',{{bubbles:true,data:val,inputType:'insertText'}}));
      }}
    }}
  }}else{{
    var newVal={clear_js}?val:(String(el.value||'')+val);
    var proto=el.tagName==='TEXTAREA'?win.HTMLTextAreaElement.prototype:win.HTMLInputElement.prototype;
    var desc=proto?Object.getOwnPropertyDescriptor(proto,'value'):null;
    if(desc&&desc.set)desc.set.call(el,newVal);else el.value=newVal;
    el.dispatchEvent(new win.Event('input',{{bubbles:true}}));
    el.dispatchEvent(new win.Event('change',{{bubbles:true}}));
  }}
  if({submit_js}){{
    var ko={{key:'Enter',code:'Enter',keyCode:13,which:13,bubbles:true,cancelable:true,isComposing:false}};
    el.dispatchEvent(new win.KeyboardEvent('keydown',ko));
    el.dispatchEvent(new win.KeyboardEvent('keypress',ko));
    el.dispatchEvent(new win.KeyboardEvent('keyup',ko));
    if(el.form&&typeof el.form.requestSubmit==='function')el.form.requestSubmit();
    else if(el.form)el.form.submit();
  }}
  function lbl(el){{try{{return String(el.innerText||el.value||el.getAttribute('aria-label')||el.placeholder||el.title||el.name||'').replace(/\s+/g,' ').trim().slice(0,40);}}catch(e){{return '';}}}}
  return JSON.stringify({{ok:true,msg:'typed into [{target}]',label:lbl(el)}});
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
            ))
        }
        AgentAction::Select { target, value } => {
            let val_js = serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_string());
            Some(format!(
                r#"(function(){{try{{
  {AGENT_HIGHLIGHT_FN}
  var el=(window.__rbAid&&window.__rbAid[{target}])||document.querySelector('[data-rb-aid="{target}"]');
  if(!el||el.tagName!=='SELECT')return JSON.stringify({{ok:false,msg:'⟦요소⟧ [{target}]⟦는 <select>가 아닙니다⟧'}});
  hi(el);
  var win=(el.ownerDocument&&el.ownerDocument.defaultView)||window;
  var want={val_js};var wl=want.toLowerCase();var idx=-1;
  for(var i=0;i<el.options.length;i++){{
    var o=el.options[i];
    if(o.value===want||o.text.trim()===want){{idx=i;break;}}
  }}
  if(idx<0){{
    for(var i=0;i<el.options.length;i++){{
      var t=el.options[i];
      if(t.value.toLowerCase().indexOf(wl)>=0||t.text.toLowerCase().indexOf(wl)>=0){{idx=i;break;}}
    }}
  }}
  if(idx<0)return JSON.stringify({{ok:false,msg:'⟦옵션⟧ "'+want+'"⟦을 찾을 수 없습니다⟧'}});
  el.selectedIndex=idx;
  el.dispatchEvent(new win.Event('input',{{bubbles:true}}));
  el.dispatchEvent(new win.Event('change',{{bubbles:true}}));
  return JSON.stringify({{ok:true,msg:'selected '+el.options[idx].text.trim()}});
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
            ))
        }
        AgentAction::Hover { target } => Some(format!(
            r#"(function(){{try{{
  {AGENT_HIGHLIGHT_FN}
  var el=(window.__rbAid&&window.__rbAid[{target}])||document.querySelector('[data-rb-aid="{target}"]');
  if(!el)return JSON.stringify({{ok:false,msg:'⟦요소⟧ [{target}]⟦를 찾을 수 없습니다⟧'}});
  hi(el);
  var w=(el.ownerDocument&&el.ownerDocument.defaultView)||window;
  var r=el.getBoundingClientRect();
  var opt={{bubbles:true,cancelable:true,view:w,clientX:r.left+r.width/2,clientY:r.top+r.height/2}};
  el.dispatchEvent(new w.PointerEvent('pointerover',opt));
  el.dispatchEvent(new w.PointerEvent('pointerenter',{{bubbles:false,clientX:opt.clientX,clientY:opt.clientY}}));
  el.dispatchEvent(new w.MouseEvent('mouseover',opt));
  el.dispatchEvent(new w.MouseEvent('mouseenter',{{bubbles:false,clientX:opt.clientX,clientY:opt.clientY}}));
  el.dispatchEvent(new w.MouseEvent('mousemove',opt));
  function lbl(el){{try{{return String(el.innerText||el.value||el.getAttribute('aria-label')||el.placeholder||el.title||el.name||'').replace(/\s+/g,' ').trim().slice(0,40);}}catch(e){{return '';}}}}
  return JSON.stringify({{ok:true,msg:'hovered [{target}]',label:lbl(el)}});
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
        )),
        AgentAction::Press { key } => {
            let key_js = serde_json::to_string(key).unwrap_or_else(|_| "\"Enter\"".to_string());
            Some(format!(
                r#"(function(){{try{{
  var k={key_js};
  var t=document.activeElement||document.body;
  var w=(t&&t.ownerDocument&&t.ownerDocument.defaultView)||window;
  var parts=k.length>1?k.split('+'):[k];var mods=parts.slice(0,-1).map(function(m){{return m.trim().toLowerCase();}});
  k=(parts[parts.length-1]||'+').trim()||' ';
  function has(){{for(var i=0;i<arguments.length;i++)if(mods.indexOf(arguments[i])>=0)return true;return false;}}
  k=({{esc:'Escape',space:' ',up:'ArrowUp',down:'ArrowDown',left:'ArrowLeft',right:'ArrowRight',del:'Delete'}})[k.toLowerCase()]||k;
  var codes={{Enter:13,Escape:27,Tab:9,Backspace:8,Delete:46,' ':32,PageUp:33,PageDown:34,End:35,Home:36,ArrowLeft:37,ArrowUp:38,ArrowRight:39,ArrowDown:40}};
  var one=k.length===1;var code=codes[k]||(one?k.toUpperCase().charCodeAt(0):0);
  var cn=k===' '?'Space':/^[a-z]$/i.test(k)?'Key'+k.toUpperCase():/^[0-9]$/.test(k)?'Digit'+k:k;
  var opt={{key:k,code:cn,keyCode:code,which:code,ctrlKey:has('ctrl','control'),shiftKey:has('shift'),altKey:has('alt'),metaKey:has('meta','cmd'),bubbles:true,cancelable:true}};
  t.dispatchEvent(new w.KeyboardEvent('keydown',opt));
  t.dispatchEvent(new w.KeyboardEvent('keypress',opt));
  t.dispatchEvent(new w.KeyboardEvent('keyup',opt));
  if(k==='Enter'&&!mods.length&&t&&t.form&&t.tagName!=='TEXTAREA'){{
    if(typeof t.form.requestSubmit==='function')t.form.requestSubmit();
    else t.form.submit();
  }}
  return JSON.stringify({{ok:true,msg:'pressed '+k}});
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
            ))
        }
        AgentAction::Scroll {
            direction,
            amount,
            target,
        } => {
            let amt = (*amount).clamp(1, 3000);
            let dir_lc = direction.trim().to_ascii_lowercase();
            let (dx, dy, mode) = match dir_lc.as_str() {
                "up" => (0, -amt, "by"),
                "left" => (-amt, 0, "by"),
                "right" => (amt, 0, "by"),
                "top" => (0, 0, "top"),
                "bottom" => (0, 0, "bottom"),
                _ => (0, amt, "by"),
            };
            let target_js = target.map_or_else(|| "null".to_string(), |id| id.to_string());
            Some(format!(
                r#"(function(){{try{{
  var tid={target_js};var mode='{mode}';var scroller=null;
  if(tid!==null){{
    var el=(window.__rbAid&&window.__rbAid[tid])||document.querySelector('[data-rb-aid="'+tid+'"]');
    while(el){{
      if(el.scrollHeight>el.clientHeight+4||el.scrollWidth>el.clientWidth+4){{scroller=el;break;}}
      el=el.parentElement;
    }}
  }}
  var se=document.scrollingElement||document.documentElement||document.body;
  if(!scroller&&se&&se.scrollHeight<=se.clientHeight+20&&se.scrollWidth<=se.clientWidth+20){{
    var bestArea=0;var alls=document.querySelectorAll('main,div,section,aside');
    for(var i=0;i<alls.length;i++){{
      var a=alls[i];
      if(a.scrollHeight>a.clientHeight+20){{
        var cs=getComputedStyle(a);
        if(cs.overflowY==='auto'||cs.overflowY==='scroll'){{
          var ar=a.clientWidth*a.clientHeight;
          if(ar>bestArea){{bestArea=ar;scroller=a;}}
        }}
      }}
    }}
  }}
  if(scroller){{
    if(mode==='top')scroller.scrollTo({{top:0,behavior:'smooth'}});
    else if(mode==='bottom')scroller.scrollTo({{top:scroller.scrollHeight,behavior:'smooth'}});
    else scroller.scrollBy({dx},{dy});
    var ms=Math.max(1,scroller.scrollHeight-scroller.clientHeight);
    var pct=Math.min(100,Math.round(scroller.scrollTop*100/ms));
    return JSON.stringify({{ok:true,msg:'scrolled container '+pct+'%'}});
  }}else{{
    if(mode==='top')window.scrollTo({{top:0,behavior:'smooth'}});
    else if(mode==='bottom')window.scrollTo({{top:se?se.scrollHeight:999999,behavior:'smooth'}});
    else window.scrollBy({dx},{dy});
    var sy=se?Math.round(se.scrollTop||window.scrollY||0):0;
    var ms2=se?Math.max(1,se.scrollHeight-(se.clientHeight||window.innerHeight||800)):1;
    var pct2=Math.min(100,Math.round(sy*100/ms2));
    return JSON.stringify({{ok:true,msg:'scrolled page '+pct2+'%'}});
  }}
}}catch(e){{return JSON.stringify({{ok:false,msg:String(e)}});}}}})()"#
            ))
        }
        _ => None,
    }
}

pub fn build_agent_text_check_js(text: &str) -> String {
    let text_js = serde_json::to_string(text.trim()).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        r#"(function(){{try{{
  var want={text_js}.toLowerCase();
  if(!want)return JSON.stringify({{found:true}});
  function hasText(doc,depth){{
    if(!doc||depth>4)return false;
    var body=doc.body||doc;
    var txt=String((body.innerText||body.textContent||'')).toLowerCase();
    if(txt.indexOf(want)>=0)return true;
    var all;try{{all=doc.querySelectorAll('*');}}catch(e){{return false;}}
    for(var i=0;i<all.length;i++){{
      if(all[i].shadowRoot&&hasText(all[i].shadowRoot,depth+1))return true;
      if(all[i].tagName==='IFRAME'){{try{{if(all[i].contentDocument&&hasText(all[i].contentDocument,depth+1))return true;}}catch(e){{}}}}
    }}
    return false;
  }}
  return JSON.stringify({{found:hasText(document,0)}});
}}catch(e){{return JSON.stringify({{found:false}});}}}})()"#
    )
}

pub fn build_agent_extract_js(kind: &str, offset: usize) -> String {
    let kind_js =
        serde_json::to_string(kind.trim().to_ascii_lowercase().as_str()).unwrap_or_else(|_| "\"tables\"".to_string());
    format!(
        r#"(function(){{try{{
  var kind={kind_js};
  var docs=[];
  function collectDocs(doc,depth){{
    if(!doc||depth>4)return;
    docs.push(doc);
    var all;try{{all=doc.querySelectorAll('*');}}catch(e){{return;}}
    for(var i=0;i<all.length;i++){{
      var h=all[i];
      if(h.shadowRoot)collectDocs(h.shadowRoot,depth+1);
      if(h.tagName==='IFRAME'){{try{{if(h.contentDocument)collectDocs(h.contentDocument,depth+1);}}catch(e){{}}}}
    }}
  }}
  collectDocs(document,0);
  function extractTables(){{
    var out=[];
    for(var d=0;d<docs.length;d++){{
      var tbls=docs[d].querySelectorAll('table');
      for(var ti=0;ti<tbls.length;ti++){{
        var tbl=tbls[ti];var cs;try{{cs=getComputedStyle(tbl);}}catch(e){{cs=null;}}
        if(cs&&(cs.display==='none'||cs.visibility==='hidden'))continue;
        var rows=tbl.querySelectorAll('tr');
        var lines=[];
        for(var ri=0;ri<rows.length&&lines.length<400;ri++){{
          var cells=rows[ri].querySelectorAll('th,td');
          if(!cells.length)continue;
          var cols=[];
          for(var ci=0;ci<cells.length;ci++){{
            cols.push(String(cells[ci].innerText||'').replace(/\s+/g,' ').replace(/\|/g,'/').trim().slice(0,120));
          }}
          lines.push('| '+cols.join(' | ')+' |');
          if(lines.length===1){{lines.push('| '+cols.map(function(){{return '---';}}).join(' | ')+' |');}}
        }}
        if(lines.length>=2)out.push(lines.join('\n'));
      }}
    }}
    return out.length?out.join('\n\n'):'(⟦표 없음⟧)';
  }}
  function extractLinks(){{
    var seen=Object.create(null);var out=[];
    for(var d=0;d<docs.length&&out.length<300;d++){{
      var as=docs[d].querySelectorAll('a[href]');
      for(var i=0;i<as.length&&out.length<300;i++){{
        var a=as[i];var href=a.href||a.getAttribute('href')||'';
        if(!href||href.indexOf('javascript:')===0||seen[href])continue;
        var txt=String(a.innerText||a.getAttribute('aria-label')||a.title||'').replace(/\s+/g,' ').trim().slice(0,80);
        if(!txt)continue;
        seen[href]=1;
        out.push('- ['+txt+']('+href+')');
      }}
    }}
    return out.length?out.join('\n'):'(⟦링크 없음⟧)';
  }}
  var data='';
  if(kind==='links')data=extractLinks();
  else if(kind==='text')data=(document.body?document.body.innerText:'');
  else if(kind==='all')data=extractTables()+'\n\n'+(document.body?document.body.innerText:'');
  else data=extractTables();
  data=String(data||'');var off=Math.min({offset},data.length),end=Math.min(data.length,off+11800);
  var head=(off>0||end<data.length)?'[chars '+off+'-'+end+' of '+data.length+(end<data.length?'; continue with offset '+end:'; end')+']\n':'';
  return JSON.stringify({{ok:true,data:head+data.slice(off,end)}});
}}catch(e){{return JSON.stringify({{ok:false,data:'',msg:String(e)}});}}}})()"#
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentPlan {
    pub actions: Vec<AgentAction>,
    pub finish_after: bool,
    pub summary: String,
    pub note: String,
}

pub(super) fn find_closing_fence(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut in_str = false;
    let mut escaped = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"```") {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Most actions one round runs.
const MAX_BATCH: usize = 10;

/// The model meant to act (it opened a control block) but nothing in it could be read.
pub fn is_malformed_agent_reply(reply: &str) -> bool {
    reply.to_ascii_lowercase().contains("```browser-action") && parse_agent_response(reply).1.is_none()
}

/// Collects every ```browser-action block, fenced on its own line or inline
/// (`` ```browser-action {...}``` ``), plus a bare JSON plan left after them.
/// Models often split one step into back-to-back blocks (action, then `done`);
/// they are merged in order so none of them leaks into the chat as raw JSON.
pub fn parse_agent_response(reply: &str) -> (String, Option<AgentPlan>) {
    const OPEN: &str = "```browser-action";
    let mut plan: Option<AgentPlan> = None;
    let mut text: Vec<&str> = Vec::new();
    let mut rest = reply;
    while let Some(start) = rest.to_ascii_lowercase().find(OPEN) {
        let body_start = start + OPEN.len();
        let Some(end_rel) = find_closing_fence(&rest[body_start..]) else {
            break;
        };
        let body = rest[body_start..body_start + end_rel].trim();
        let block_end = body_start + end_rel + 3;
        match parse_action_plan_json(body) {
            Some(p) => {
                text.push(&rest[..start]);
                merge_plan(&mut plan, p);
            }
            None => text.push(&rest[..block_end]),
        }
        rest = &rest[block_end..];
    }
    match parse_action_plan_json(rest.trim()) {
        Some(p) => merge_plan(&mut plan, p),
        None => text.push(rest),
    }
    let cleaned = text
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    match plan {
        Some(p) => (cleaned, Some(p)),
        None => (reply.to_string(), None),
    }
}

fn merge_plan(acc: &mut Option<AgentPlan>, next: AgentPlan) {
    let Some(a) = acc else {
        *acc = Some(next);
        return;
    };
    if a.finish_after {
        return; // already finished; later blocks are noise
    }
    let room = MAX_BATCH.saturating_sub(a.actions.len());
    let overflow = next.actions.len() > room;
    a.actions.extend(next.actions.into_iter().take(room));
    a.finish_after = next.finish_after && !overflow;
    if !next.summary.is_empty() {
        a.summary = next.summary;
    }
    if !next.note.is_empty() {
        a.note = next.note;
    }
}

pub(super) fn parse_action_plan_json(raw: &str) -> Option<AgentPlan> {
    let val: Value = serde_json::from_str(raw).ok()?;
    let top_done = val.get("done").and_then(|v| v.as_bool()).unwrap_or(false);
    let top_summary = val
        .get("summary")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let note = val
        .get("note")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();

    if let Some(arr) = val.get("actions").and_then(|v| v.as_array()) {
        let mut actions = Vec::new();
        let mut finish_after = top_done;
        let mut summary = top_summary;
        for item in arr {
            match parse_action_value(item) {
                Some(AgentAction::Done { summary: s }) => {
                    finish_after = true;
                    if !s.is_empty() {
                        summary = s;
                    }
                    break;
                }
                // Cut off: the rest is planned again next round, so this is not the end.
                _ if actions.len() >= MAX_BATCH => {
                    finish_after = false;
                    break;
                }
                Some(act) => actions.push(act),
                None => actions.push(AgentAction::Invalid {
                    raw: item.to_string().chars().take(120).collect(),
                }),
            }
        }
        if actions.iter().all(|a| matches!(a, AgentAction::Invalid { .. })) && !finish_after {
            return None;
        }
        return Some(AgentPlan {
            actions,
            finish_after,
            summary,
            note,
        });
    }

    let act = parse_action_value(&val)?;
    match act {
        AgentAction::Done { summary: s } => Some(AgentPlan {
            actions: Vec::new(),
            finish_after: true,
            summary: if !s.is_empty() { s } else { top_summary },
            note,
        }),
        other => Some(AgentPlan {
            actions: vec![other],
            finish_after: top_done,
            summary: top_summary,
            note,
        }),
    }
}

pub(super) fn parse_target_id(val: &Value) -> Option<usize> {
    val.get("target")
        .or_else(|| val.get("id"))
        .or_else(|| val.get("element_index"))
        .and_then(|v| v.as_u64())
        .map(|n| n as usize)
}

pub(super) fn parse_action_value(val: &Value) -> Option<AgentAction> {
    let act = val.get("action")?.as_str()?.trim().to_ascii_lowercase();
    match act.as_str() {
        "navigate" => Some(AgentAction::Navigate {
            url: val.get("url")?.as_str()?.trim().to_string(),
        }),
        "click" => Some(AgentAction::Click {
            target: parse_target_id(val)?,
        }),
        "click_text" => {
            let text = val.get("text")?.as_str()?.trim().to_string();
            if text.is_empty() {
                return None;
            }
            Some(AgentAction::ClickText { text })
        }
        "type" => Some(AgentAction::Type {
            target: parse_target_id(val)?,
            text: val.get("text")?.as_str()?.to_string(),
            submit: val.get("submit").and_then(|v| v.as_bool()).unwrap_or(false),
            clear: val.get("clear").and_then(|v| v.as_bool()).unwrap_or(true),
        }),
        "select" => Some(AgentAction::Select {
            target: parse_target_id(val)?,
            value: val.get("value")?.as_str()?.to_string(),
        }),
        "hover" => Some(AgentAction::Hover {
            target: parse_target_id(val)?,
        }),
        "press" => Some(AgentAction::Press {
            key: val.get("key")?.as_str()?.to_string(),
        }),
        "scroll" => Some(AgentAction::Scroll {
            direction: val
                .get("direction")
                .and_then(|v| v.as_str())
                .unwrap_or("down")
                .to_string(),
            amount: val.get("amount").and_then(|v| v.as_i64()).unwrap_or(520) as i32,
            target: val.get("target").and_then(|v| v.as_u64()).map(|n| n as usize),
        }),
        "open_tab" => Some(AgentAction::OpenTab {
            url: val.get("url")?.as_str()?.trim().to_string(),
        }),
        "switch_tab" => Some(AgentAction::SwitchTab {
            tab: val.get("tab")?.as_u64()? as usize,
        }),
        "close_tab" => Some(AgentAction::CloseTab {
            tab: val.get("tab")?.as_u64()? as usize,
        }),
        "extract" => Some(AgentAction::Extract {
            kind: val
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("tables")
                .trim()
                .to_ascii_lowercase(),
            copy: val.get("copy").and_then(|v| v.as_bool()).unwrap_or(false),
            offset: val.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
        }),
        "web_search" | "search_web" | "search" => {
            let query = val
                .get("query")
                .or_else(|| val.get("text"))?
                .as_str()?
                .trim()
                .to_string();
            (!query.is_empty()).then_some(AgentAction::WebSearch { query })
        }
        "back" => Some(AgentAction::Back),
        "forward" => Some(AgentAction::Forward),
        "reload" => Some(AgentAction::Reload),
        "wait" => Some(AgentAction::Wait {
            ms: val.get("ms").and_then(|v| v.as_u64()).unwrap_or(1000).clamp(100, 5000),
        }),
        "wait_for" => {
            let text = val.get("text")?.as_str()?.trim().to_string();
            if text.is_empty() {
                return None;
            }
            Some(AgentAction::WaitFor {
                text,
                timeout_ms: val
                    .get("timeout_ms")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(5000)
                    .clamp(300, 8000),
            })
        }
        "find_in_page" | "find" => {
            let text = val
                .get("text")
                .or_else(|| val.get("query"))?
                .as_str()?
                .trim()
                .to_string();
            (!text.is_empty()).then_some(AgentAction::FindInPage { text })
        }
        "read_tab" => Some(AgentAction::ReadTab {
            tab: val.get("tab")?.as_u64()? as usize,
        }),
        "pdf_page" => Some(AgentAction::PdfPage {
            page: val.get("page")?.as_u64()?.clamp(1, 100_000) as u32,
        }),
        "pdf_search" => {
            let text = val
                .get("text")
                .or_else(|| val.get("query"))?
                .as_str()?
                .trim()
                .to_string();
            (!text.is_empty()).then_some(AgentAction::PdfSearch { text })
        }
        "fill_form" => {
            let fields: Vec<(usize, String)> = val
                .get("fields")?
                .as_array()?
                .iter()
                .filter_map(|f| {
                    let value = f.get("value").or_else(|| f.get("text"))?;
                    let value = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
                    Some((parse_target_id(f)?, value))
                })
                .take(30)
                .collect();
            (!fields.is_empty()).then_some(AgentAction::FillForm { fields })
        }
        "bookmarks_search" | "bookmark_search" => Some(AgentAction::BookmarksSearch {
            query: val.get("query")?.as_str()?.trim().to_string(),
        }),
        "add_bookmark" | "bookmark_add" => {
            let url = val.get("url")?.as_str()?.trim().to_string();
            let title = val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let note = val
                .get("note")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            (!url.is_empty()).then_some(AgentAction::BookmarkAdd { url, title, note })
        }
        "update_bookmark" | "bookmark_update" => {
            let url = val.get("url")?.as_str()?.trim().to_string();
            let title = val.get("title").and_then(|v| v.as_str()).map(str::to_string);
            let note = val.get("note").and_then(|v| v.as_str()).map(str::to_string);
            (!url.is_empty()).then_some(AgentAction::BookmarkUpdate { url, title, note })
        }
        "delete_bookmark" | "bookmark_delete" => {
            let url = val.get("url")?.as_str()?.trim().to_string();
            (!url.is_empty()).then_some(AgentAction::BookmarkDelete { url })
        }
        "get_settings" => Some(AgentAction::GetSettings),
        "update_settings" | "set_settings" => {
            let mut patch = val.as_object()?.clone();
            patch.remove("action");
            patch.remove("reason");
            Some(AgentAction::SetSettings { patch })
        }
        "history_search" => Some(AgentAction::HistorySearch {
            query: val.get("query")?.as_str()?.trim().to_string(),
        }),
        "cite" => Some(AgentAction::Cite {
            style: val
                .get("style")
                .and_then(|v| v.as_str())
                .unwrap_or("apa")
                .trim()
                .to_ascii_lowercase(),
        }),
        "wait_for_network_idle" | "wait_idle" => Some(AgentAction::WaitForNetworkIdle {
            timeout_ms: val
                .get("timeout_ms")
                .and_then(|v| v.as_u64())
                .unwrap_or(6000)
                .clamp(500, 15_000),
        }),
        "screenshot" => Some(AgentAction::Screenshot),
        "read_file" => {
            let path = val.get("path")?.as_str()?.trim().to_string();
            (!path.is_empty()).then_some(AgentAction::ReadFile { path })
        }
        "write_file" => {
            let path = val.get("path")?.as_str()?.trim().to_string();
            let content = val.get("content")?.as_str()?.to_string();
            let append = val.get("append").and_then(|v| v.as_bool()).unwrap_or(false);
            (!path.is_empty()).then_some(AgentAction::WriteFile { path, content, append })
        }
        "run_command" | "shell" | "terminal" => {
            let command = val
                .get("command")
                .or_else(|| val.get("cmd"))?
                .as_str()?
                .trim()
                .to_string();
            let cwd = val
                .get("cwd")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let timeout_secs = val
                .get("timeout_secs")
                .and_then(|v| v.as_u64())
                .unwrap_or(30)
                .clamp(5, 120);
            (!command.is_empty()).then_some(AgentAction::RunCommand {
                command,
                cwd,
                timeout_secs,
            })
        }
        "done" => Some(AgentAction::Done {
            summary: val
                .get("summary")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod label_tests {
    #[test]
    fn small_talk_skips_the_agent() {
        use super::is_small_talk as s;
        for t in ["하이", "안녕!", "고마워 ㅎㅎ", "hi", "ok", "ㅋㅋㅋ"] {
            assert!(s(t), "{t}");
        }
        for t in [
            "확인해줘",
            "로그인해줘",
            "예약 부탁해",
            "요약해줘",
            "다음 눌러",
            "이 표 추출",
            "search rust",
            "로그인 버튼 클릭해 줘 그리고 메일함 열어줘",
        ] {
            assert!(!s(t), "{t}");
        }
    }

    #[test]
    fn labels_replace_element_numbers() {
        use super::label_action_desc as l;
        assert_eq!(l("요소 [10] 클릭", "다음 페이지"), "\"다음 페이지\"[10] 클릭");
        assert_eq!(l("요소 [3]에 \"rust\" 입력", "검색"), "\"검색\"[3]에 \"rust\" 입력");
        assert_eq!(l("요소 [10] 클릭", "  "), "요소 [10] 클릭");
        assert_eq!(l("스크롤 (down)", "x"), "스크롤 (down) · \"x\"");
    }

    #[test]
    fn parses_pc_file_and_terminal_actions() {
        use super::{AgentAction, parse_agent_response};
        let r = parse_agent_response(r##"```browser-action
{"actions":[{"action":"read_file","path":"notes.md"},{"action":"write_file","path":"out/report.md","content":"# Hi","append":true},{"action":"run_command","cmd":"echo hi","cwd":"out","timeout_secs":999}]}
```"##)
            .1
            .expect("plan");
        assert_eq!(
            r.actions,
            vec![
                AgentAction::ReadFile {
                    path: "notes.md".into()
                },
                AgentAction::WriteFile {
                    path: "out/report.md".into(),
                    content: "# Hi".into(),
                    append: true
                },
                AgentAction::RunCommand {
                    command: "echo hi".into(),
                    cwd: Some("out".into()),
                    timeout_secs: 120
                },
            ]
        );
    }
}
