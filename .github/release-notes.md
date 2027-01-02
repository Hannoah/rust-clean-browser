초경량 순수 Rust 웹 브라우저 — 적은 메모리, 빠른 로딩, Chrome 북마크 연동.
*Ultra-lightweight pure-Rust web browser — low memory, instant page loads, Chrome bookmark import.*

## 이번 버전 (v0.7.3)

- **GitHub 다크모드 흰색 파비콘 캐시 오염 완전 수정**:
  - `is_white_silhouette()` 검사를 `store_from_webview()`뿐 아니라 공통 저장 함수 `store()`로 이동해 정적 HTML/`webicons:` 경로에서도 `favicon-dark.png`(순백 실루엣) 저장을 거부하고 자동으로 어두운 `/favicon.ico`로 폴백합니다.
- **macOS `WKWebView` Safari `User-Agent` 적용**:
  - 기본 `WKWebView` UA에 빠져 있던 `Version/... Safari/605.1.15`를 시스템 `Safari.app/Contents/Info.plist`에서 동적으로 읽어 설정함으로써, Google 검색 등 주요 사이트가 축소된 구형 WebView UI 대신 정상 데스크톱 UI(사이트 아이콘 등)를 내려주도록 개선했습니다.
- **전반적 UI 간격·정렬·히트타깃 정리**:
  - 상단 크롬(탭·새 탭 버튼·툴바·주소창 내부 버튼·유틸리티 그룹·북마크 바), 팝업(설정 너비 `344 → 376px`·다운로드·북마크·명령 팔레트), AI 사이드바, 내장 페이지(`rust://home`/`bookmarks`/`history`/`reading-list`)의 버튼 간격·패딩·높이 리듬을 일관되게 다듬고 관련 높이 계산식을 동기화했습니다.
- **CI `clippy -D warnings` 경고 5건 정리**:
  - `src/translate.rs`, `src/chat/mod.rs`의 `question_mark`, `collapsible_if`, `too_many_arguments`, `field_reassign_with_default` 경고를 제거했습니다.

## v0.7.2

- **웹·AI 번역 누락 및 엄격한 CSP 차단 수정**:
  - `web_apply_range_js()`에서 `tpl.innerHTML`을 제거하고 순수 DOM 토크나이저(`createTextNode`·`createComment`·`createDocumentFragment`)로 교체해 GitHub·Google·YouTube·X·Notion 같은 **Trusted Types CSP** 사이트에서도 번역이 정상 반영됩니다.
  - 단일 패스 엔티티 디코딩(`&amp;lt;` 이중 디코딩 방지), 단독 `<` 보존, 깨진 응답 시 원본 DOM 노드 보존을 함께 적용했습니다.
  - `serializeBlock`이 글자 없는 아이콘·기호 `<span>`의 자식을 먼저 순회해 고아 `atomic` 인덱스를 남기던 버그를 수정해, 아이콘이 포함된 버튼·링크·메뉴 블록도 정상 번역됩니다.
  - `<div>텍스트<div>하위 블록</div></div>` 같은 혼합 컨테이너의 직접 텍스트 노드와 독립 인라인 요소(`<span>` 등)도 번역 대상에 포함하고, `MutationObserver` 증분 번역(`collectMore`)의 `pendingStart` 덮어쓰기 레이스를 `inFlight`/`queued` 직렬화로 해결했습니다.
  - Haiku AI 번역의 최대 처리량을 `HAIKU_MAX_ITEMS` `30 → 40`, `HAIKU_MAX_CHUNKS` `12 → 24`로 확장하고 `claude` CLI 동시 실행을 `Semaphore::new(3)`으로 제한했으며, 공통 UI 라벨(`Click`, `Save`, `Home`, `Actions`, `Issues` 등)도 번역하도록 프롬프트를 보완했습니다.
- **macOS 실행 시 창이 다른 앱 뒤에서 뜨던 문제 수정**:
  - `focus_main_window()`에서 macOS 14+의 `NSApplication::activate()`를 호출하고(`respondsToSelector`로 macOS 11~13 호환 유지), `can_create_surfaces` 최초 창 생성 직후 포커스·활성화를 호출하도록 수정했습니다.

## v0.7.1

- **번역 품질 대폭 개선 & `AI 번역 (Haiku)` 옵션 추가**:
  - Clean·JS 모드 모두 텍스트 노드 대신 **문장·블록 단위(`format=html`)**로 묶어 번역하고 인라인 태그(`<a>`, `<b>`, `<strong>`, `<em>`, `<span>`)와 `<code>`/`translate="no"`/`.notranslate`를 보존·재배치해 어순과 조사를 크게 개선했습니다.
  - 페이지 언어(`page_lang`)를 `sl=`로 명시해 짧은 UI 단어 오감지를 줄이고, JS 모드에서는 `<template>` 재조립으로 이벤트 리스너를 보존하며 `MutationObserver`로 동적 로딩 콘텐츠도 자동 번역합니다.
  - 설정 팝업에 **`AI 번역 (Haiku)`** 토글을 추가했습니다(기본 OFF = Google 번역). Anthropic API 키가 있으면 API로, 없으면 로컬 `claude --model haiku` CLI로 실행하며, 모델 버전이 바뀌거나 구버전이 `404`를 반환하면 `ChatConfig` 프리셋 및 `/v1/models`에서 최신 Haiku 모델을 자동 탐색해 재시도합니다.
- **PDF 리더 단축키 자동 포커스 및 macOS `Cmd` 포워딩**:
  - PDF WebView 마운트/복귀/로드 완료 시 자동 포커스(`wv.focus()`)를 호출해 클릭 전에도 단일 키 단축키가 동작하도록 했습니다.
  - macOS에서 `Cmd+S` / `Cmd+Shift+S` / `Cmd+F` / `Cmd+Z` / `Cmd+Shift+Z` / `Cmd+Y` / `Cmd+=` / `Cmd+-` / `Cmd+0`을 PDF 리더로 전달하고, 한글 IME `Shift+/`(`?`)도 지원합니다.
- **GitHub 등 다크모드 흰색 파비콘 캐시 오염 수정**:
  - `store_from_webview()`에서 투명 배경 순백 실루엣(예: macOS 다크 모드에서 GitHub JS가 교체한 `favicon-dark.png`)을 거부하고 정적 HTML 아이콘 fetch로 폴백하도록 수정했습니다.

## v0.7.0

- **차세대 PDF 리더 & 필기 엔진 업그레이드 (`noahs-press` 전체 이식)**:
  - 기존 뷰어 위에 스크립트를 덧씌우던 방식을 벗어나, 독립 React/Vite PDF 리더(`pdf-reader/` → `vendor/pdfjs/reader/`)를 내장해 기존 `/build/pdf.mjs`·`/build/pdf.worker.mjs`와 함께 동작합니다(Rust/CI 빌드에 Node 불필요).
  - **필기 & 주석**: 글리프 밀착 텍스트 형광펜/밑줄/메모/복사, 필압 펜(`LiveInk` 별도 레이어·도형 자동 보정), 직선 스냅 형광펜(마커 아래 본문 자동 추출), 도형(선/화살표/사각/타원), 텍스트 상자, 올가미(이동/색상 변경/복제/삭제), 지우개(3단계 크기·드래그 삭제·펜 더블탭 토글), 메모핀, 레이저 포인터, 팜 리젝션/손가락 필기 토글, 페이지별 Undo/Redo.
  - **리더 경험**: 연속 스크롤(가상화) · 단면 · 양면 보기(책등 그림자), 5% 단위 라이브 CSS 줌(커서/핀치 기준·관성 스크롤), 라이트/세피아/다크 테마, 좌측 서랍(목차·썸네일·형광펜/마커 모아보기 & 모두 복사·북마크), 본문 검색(`/`·`Ctrl+F`), 전체 쪽 그리드(`G`), TTS 듣기(`L`, 한국어 문장 병합·하이라이트·MediaSession), Tiptap 기반 **스터디 노트** 서랍(`N`, 체크리스트·코드 블록·형광펜 가져오기·`.md` 내보내기), 한글 IME 안전 `e.code` 단축키(`?`), 터치 핀치/팬/플링/두 손가락 탭 Undo.
  - **영구 저장 & PDF 내보내기**: `GET/PUT /ann/<token>`으로 북마크·노트·형광펜·필기·메모핀·마지막 읽은 페이지를 로컬(`pdf_annotations/<sha256>.json`)에 자동 저장하며, `Ctrl+S` / `Ctrl+Shift+S` 시 `pdf-lib`로 한글 텍스트 상자(캔버스 PNG 임베드) 포함 주석을 실제 PDF 바이트에 구워 저장합니다.
- **v0.6.1 이후 안정성·macOS 통합 수정 포함**:
  - macOS Finder/외부 앱에서 연 PDF·URL을 `application:openURLs:` delegate로 수신(`CFBundleDocumentTypes` 등록).
  - 북마크 워터폴 팝업 드래그앤드롭 컬럼 매핑 회귀 수정.
  - macOS에서 JS 탭 세션 쿠키 저장 시 NSRunLoop 재진입 panic으로 앱이 종료되던 문제 수정.

## v0.6.1

- **북마크 중첩 폴더 워터폴(가로 확장) 팝업**: 폴더 안의 폴더를 클릭(또는 `→`)하면 같은 팝업을 덮어쓰지 않고 오른쪽에 나란히 새 컬럼이 슬라이드 인으로 열립니다. 이미 열린 폴더를 다시 누르거나 `←` / `Backspace`를 누르면 해당 컬럼이 접히며, 창 오른쪽 경계를 넘지 않도록 자동으로 좌측 이동·최대 열 수를 조절합니다.

## v0.6.0

- **macOS 복붙·편집 단축키(`Cmd+C/V/X/A/Z`) 수정**:
  - `vendor/wry`에 macOS 표준 `Edit` 메뉴(`Undo`/`Redo`/`Cut`/`Copy`/`Paste`/`Select All`)를 추가해 JS 모드(`WKWebView`)에서 복붙·잘라내기·전체선택·실행취소가 정상 동작합니다.
  - Blitz 입력창(주소창·사이드바·검색바·명령 팔레트·북마크 편집창)은 한글 IME/대문자 상태에서도 물리 키 기준으로 `Cmd/Ctrl+C/V/X/A`가 동작합니다.
- **동적·모던 UI 업그레이드**:
  - 일회성 진입 모션(홈 히어로·검색창·빠른 실행·Bento 카드, 토스트 슬라이드 인), 카드/타일 호버 리프트, 주소창 원클릭 **URL 복사** + 체크 피드백을 추가했습니다(상시 무한 애니메이션 없음).
  - `북마크` · `방문 기록` · `읽기 목록` 관리 페이지에 공용 상단 전환 내비 바를 추가했습니다.
- **크롬 핵심 기능 6종 추가**:
  - **시크릿 창** (`Cmd+Shift+N` / `Ctrl+Shift+N`): 전용 보라-슬레이트 테마·배지, `with_incognito(true)`, 방문 기록·쿠키·세션·캐시·AI 대화 기록·파비콘 미저장 및 창/MCP/single-instance 완전 격리.
  - **인터넷 사용 기록 삭제** (`Cmd+Shift+Delete` / 설정·팔레트): 방문 기록·캐시·쿠키 및 사이트 데이터(JS WebView 포함)·다운로드 목록 선택 삭제 모달.
  - **탭 음소거**: 탭의 스피커 버튼 클릭 및 우클릭 메뉴(`사이트 소리 끄기/켜기`)로 JS 탭의 `<video>`/`<audio>` 음소거 전환.
  - **전체화면 토글**: macOS `Cmd+Ctrl+F`(JS WebView 포커스 포함), Windows/Linux `F11`, 설정·팔레트에서 테두리 없는 전체화면 전환.
  - **탭 그룹 / 컬러 태그**: 6색 컬러 그룹 생성·이동·접기/펼치기·그룹 해제·닫기, 그룹 연속 배치 및 드래그 합류/해제, 세션 자동 저장.
  - **읽기 목록** (`rust://reading-list`): 나중에 읽을 웹페이지 로컬 저장, 읽음/안 읽음 필터, 현재 페이지 추가, 삭제.
- **북마크 설명/메모 및 에이전트 제어 대폭 강화**:
  - 북마크에 설명/메모(`note`)를 저장·편집할 수 있으며, 북마크 관리자와 검색에도 표시/반영됩니다.
  - 내장 AI 에이전트와 외부 MCP 브리지 모두 **북마크 추가·수정·삭제**(메모 포함) 및 **브라우저 설정 조회·변경**(테마·검색엔진·언어·북마크 바·트래커 차단·HTTPS-Only·배율·리더 모드·JS 호스트)을 지원합니다(API 키·토큰 등 민감 정보는 비노출).

## v0.5.65

- **AI 마우스 커서 움직임 자연스럽게 개선**:
  - 직선 `transition` 대신 `requestAnimationFrame` 기반 2차 베지어 곡선 경로와 거리 비례 시간(220~540ms), cubic ease-in-out 가감속으로 이동합니다.
  - 화살표 꼭짓점(`4px, 3px`)을 실제 클릭 중심에 정확히 맞추고, 첫 등장 슬라이드·도착 시 눌림(`scale(0.84)`) + 파문 링 동기화·중간 이동 취소 이어가기를 추가했습니다.
- **GPT 스타일 1줄 도구 실행 상태 UI**: 실행 중에는 전체 도구 목록 대신 현재 동작 1줄(`· N단계`)만 깔끔하게 표시하고, 완료 후에는 접힌 `도구 N개 사용 ▸` 행을 클릭해 펼쳐볼 수 있습니다.
- **원클릭 스킬 저장**: AI 답변 하단의 `스킬 저장` 버튼을 누르거나 채팅에 `"이거 스킬로 만들어줘"` / `"스킬로 저장"`을 입력하면 직전 작업을 재사용 가능한 원클릭 스킬(프리셋)로 바로 저장합니다.
- **AI 사이드바 UI 톤앤매너 통일**: `--surface-2` 캔버스 위 `--surface` 카드 계층, 코발트 `--accent`(`#2563eb`) 포인트로 메인 크롬·설정 팝업과 통일했습니다(AI 커서 색상도 `#2563eb`로 통일).
- **macOS `screenshot` 도구 안내 개선**: Windows 전용 `PrintWindow` 기반이라 macOS에서 `창 핸들을 얻지 못했습니다`로 혼란스럽던 오류 대신 `extract` 사용 안내를 명확히 반환합니다.

## v0.5.64

- **AI 제어 중 새 탭(`target="_blank"`) 이동 시 사이드바/작업이 사라지던 버그 수정**: 네이버 메일처럼 링크가 새 탭으로 열릴 때, 기존 탭에 남아 있던 `agent_run.target_tab_id`·`awaiting_load`와 사이드바 표시 상태(`sidebar_tabs`)를 새 탭으로 함께 넘겨 에이전트가 끊기지 않고 이어서 분석하도록 고쳤습니다.

## v0.5.63

- **Codex 등 CLI 오류 메시지 잘림 수정**: `stderr` 앞 400자 대신 마지막 `ERROR:`/`error:` 줄(없으면 끝 400자)을 표시해, Codex 시작 경고(`skill`·`approval`)에 실제 실패 원인이 가려지지 않도록 개선했습니다.

## v0.5.62

- **전용 Agent 마우스 커서 표시**: 내장 AI 에이전트와 외부 MCP 에이전트가 페이지 요소를 클릭·입력·호버·검색할 때, 사용자 마우스와 분리된 전용 `AI` 커서(`#__rb-agent-cursor`, 부드러운 이동 애니메이션 + 클릭 파문 링 + 3.5초 후 자동 페이드아웃)가 표시됩니다. `createElementNS` 기반이라 엄격한 Trusted Types CSP 환경에서도 안전하게 동작합니다.

## v0.5.61

- **닫기(`×`) 버튼 클릭 범위 확대**: 탭 닫기 버튼(`.tab-close`)을 `18×18px → 24×24px`(클릭 면적 약 78% 확대)로 키우고, 설정·북마크 편집 팝업의 닫기 버튼(`.set-close`, `.ed-close`)도 `24×24px → 28×28px`로 넓혔습니다.

## v0.5.60

- **외부 에이전트용 내장 MCP 브리지 추가** (기본 OFF, `설정 → 에이전트 제어 (MCP)` 토글):
  - `rust-browser --mcp` 명령으로 stdio MCP 서버(JSON-RPC 2.0)를 실행해, Claude Code·Codex·Antigravity·Cursor 등 외부 에이전트가 현재 로그인된 브라우저 세션·쿠키를 그대로 활용할 수 있습니다.
  - 보안: 기본 비활성화, 루프백(`127.0.0.1:0`) 전용, `0600` 권한 파일의 128비트 CSPRNG 토큰 검증, 셸·파일·임의 JS 실행 미노출, `rust://` 쿼리 파라미터(삭제/초기화 등) 및 `file://`·`javascript:` 차단.
  - 제공 도구(10종): `list_tabs`, `switch_tab`, `open_tab`, `navigate`, `get_page_text`, `find_in_page`, `click_selector`, `fill_form`, `search_bookmarks`, `search_history`.

## v0.5.59

- **새 탭(`+`) 시 북마크 바 파비콘 깜빡임 수정**:
  - 캐시된 로컬 파비콘(`favicons3/`)을 인메모리 캐시(`favicon::read_cached_bytes`)에서 즉시 반환하도록 변경해, 크롬 UI가 다시 그려질 때마다 비동기 디스크 재로딩으로 아이콘이 사라졌다 나타나던 깜빡임을 제거했습니다.
  - `wait_for_images` 대기 한도를 25ms → 60ms로 조정해 다수 아이콘이 한꺼번에 디코딩될 때 정상 아이콘이 `BROKEN_SRCS`에 잘못 등록되지 않도록 보완했습니다.
- **페이지 번역 속도·품질 개선**:
  - 페이지 내 중복 문구 제거 및 최대 2,000건 인메모리 번역 캐시를 적용해 재번역·공통 UI 문구 처리 속도를 높이고 API 호출량을 줄였습니다.
  - `<kbd>`·`<samp>`·`<var>` 태그와 단독 URL/이메일 주소를 번역 대상에서 제외해 단축키·명령·주소가 깨지지 않도록 개선했습니다.

## v0.5.58

- **주소창 원클릭 번역 버튼**: `★` 북마크·리더 모드 버튼 옆에 `번역` 아이콘(`Alt+T` / `Option+T`)을 추가했습니다. 번역 중에는 강조 표시되며 클릭 한 번으로 원문 복원이 가능합니다.
- **탭 우클릭 메뉴 및 탭 고정**: 탭을 우클릭해 `새로고침`, `탭 복제`, `탭 고정`/`고정 해제`, `다른 탭 닫기`, `오른쪽 탭 닫기`, `닫은 탭 다시 열기`, `탭 닫기`를 실행할 수 있습니다. 고정된 탭은 왼쪽에 아이콘 크기로 정렬되고 세션에 저장되며 일괄 닫기에서 보호됩니다. 명령 팔레트(`Cmd+K`)에도 `탭 복제`·`탭 고정`·`인쇄`를 추가했습니다.
- **인쇄(`Cmd+P` / `Ctrl+P`)**: JS 모드 페이지에서 네이티브 인쇄 대화상자를 엽니다.
- **기본 검색 엔진 선택**: `설정` 팝업에서 `Google` · `Naver` · `DuckDuckGo` · `Bing` 중 기본 검색 엔진을 전환할 수 있습니다.

## v0.5.57

- **Windows CI `cargo clippy --all-targets -- -D warnings` 실패 수정**:
  - `src/app/mod.rs`의 `AppEvent::WebViewShortcut`에 `#[cfg_attr(not(target_os = "macos"), allow(dead_code))]`를 추가했습니다.
  - `src/bookmark_sync.rs` 상단에 있던 `#[cfg(test)] mod tests`를 파일 하단으로 이동해 `clippy::items_after_test_module`을 해소했습니다.
- **파비콘 오귀속 및 모노그램 색상 불일치 수정**:
  - JS 모드 WebView 파비콘 캡처 시 지연된 탭 URL 대신 실제 `location.href`를 사용해, 로그인/SSO 리다이렉트 중 다른 사이트 아이콘이 잘못 저장되지 않도록 수정했고 HTML 응답(`text/html`)을 조기에 거릅니다.
  - 캐시되지 않은 사이트의 모노그램 배지 색상을 전체 URL(쿼리 포함) 대신 호스트 기준으로 해시해 같은 사이트가 항상 같은 색으로 표시됩니다.

## v0.5.56

- **CI `cargo clippy --all-targets -- -D warnings` 실패 수정**:
  - `src/app/popup.rs`의 `show_popup`에 기존 `build_popup_window` 관례와 동일하게 `#[allow(clippy::too_many_arguments)]`를 추가했습니다.
  - `src/app/navigation.rs`의 `macos_shortcut_key`를 `#[cfg(test)] mod tests` 위로 이동해 `clippy::items_after_test_module`을 해소했습니다.
- **방문 기록 페이지(`rust://history`) 전환 보강**: 검색창·버튼·행·삭제 아이콘에 `HOME_CSS`·`BOOKMARKS_CSS`와 일관된 짧은 `transition` 및 호버 이동을 추가했습니다.
- **macOS 단축키 표기 일관화**: 새 탭 홈 힌트(`⌘L`·`⌘K`·`⌘F`) 및 다운로드 팝업 하단(`⌘J`)을 OS별 `⌘`/`Ctrl+` 표기에 맞췄습니다.

## v0.5.55

- 북마크·설정·우클릭 메뉴·다운로드·자동완성·명령 팔레트 팝업 디자인과 동적 UI를 개선했습니다.
  - 모든 팝업 외곽에 상단 내부 하이라이트를 추가하고, 열림 애니메이션(`rb-drop`)을 더 부드럽게 다듬었습니다.
  - 북마크 폴더 팝업의 수정/삭제 아이콘을 `opacity` 페이드로 전환해 호버 시 제목 위치가 흔들리지 않도록 했고, 행·화살표 호버 슬라이드와 아이콘 강조를 추가했습니다.
  - 설정 팝업을 `--surface-2` 캔버스 위 카드 계층으로 정리하고, 호버 리프트·악센트 색 전환 및 클릭한 토글 스위치만 부드럽게 미끄러지는 슬라이드 애니메이션을 적용했습니다.
  - 우클릭 메뉴·북마크 편집·다운로드·자동완성·명령 팔레트의 호버 이동·그림자·선택 강조를 통일했습니다.

## v0.5.54

- **`설정` 팝업 헤더**의 `설정` 제목 옆에 현재 버전 배지(`v0.5.54`)를 표시했습니다.

## v0.5.53

- **강력 새로고침**(`Cmd/Ctrl+Shift+R`, `Cmd/Ctrl+F5`, `Shift+F5`)이 정상 동작하도록 수정했습니다. (Clean 모드: 캐시 제거 + `no-cache` 재요청, JS 모드: macOS `WKWebView` 네이티브 `reloadFromOrigin()`)
- **macOS JS 모드(WebView) 포커스 시 `Cmd` 단축키 미동작 수정**: `WryWebView::performKeyEquivalent:`에서 `keyCode()` 기준으로 브라우저 단축키(`Cmd+R`/`Cmd+Shift+R`/`Cmd+K`/`Cmd+T`/`Cmd+W`/`Cmd+L`/`Cmd+F` 등)를 앱으로 직접 전달합니다. 한글 입력 상태에서도 동작하며 `Cmd+C/V/X/A/Z` 등 편집 단축키는 기존대로 유지됩니다.
- **설정 버튼 위치 이동**: 타이틀바 우측에 혼자 있던 `설정` 버튼을 툴바 우측(`다운로드` · `AI` · `⚙`)으로 옮기고 팝업 위치를 툴바 기준(`chrome_height + 2`)으로 맞췄습니다.

## v0.5.52

- 아이콘과 버튼에 마우스를 올리면 설명이 보이도록 **플로팅 `title` 툴팁** 창을 추가했습니다. (Blitz가 네이티브 HTML 툴팁을 그리지 않던 문제 해결; JS 모드 WebView 및 팝업 위에도 표시, 380ms 지연, 모니터 경계 보정, 이동·클릭·스크롤·포커스 이탈 시 자동 숨김)
- 설명이 빠져 있던 아이콘 버튼(`탭 닫기`, `최소화`/`최대화`/`복원`/`닫기`, `북마크 더보기`, `뒤로`, `이전 찾기`/`다음 찾기`, 방문 기록 `삭제` 등)에 툴팁을 추가했습니다.

## v0.5.51

- 상단 크롬과 탭을 단순하게 정리하고 보조 기능·상태 정보를 **`설정` 팝업** 하위로 모았습니다.
  - 타이틀바에서 중복 테마 버튼을 제거하고, 탭의 `JS` 배지와 툴바의 `Clean/JS` 전환 필·상태 클러스터(차단 수/메모리)·중복 아이콘(`찾기`·`방문 기록`·`북마크 관리자`)을 제거해 주소창 공간을 넓혔습니다.
  - **`설정` 팝업**을 빠른 이동(`방문 기록`·`북마크`·`찾기`·`새 창`), 테마·언어, 현재 페이지(`이 페이지 번역`/`원문 보기`·`JS 호환 모드`·`이 사이트 팝업 허용`), 개인정보 및 화면(`북마크 바`·`트래커·광고 차단` 및 차단 수 배지·`HTTPS-Only`), 데이터 및 관리(`메모리 즉시 회수` 및 MB/절전 배지·`Chrome에서 가져오기`·`업데이트`) 구조로 재정리했습니다.
  - 주소창 안내 문구를 `검색어 또는 URL 입력`으로 간소화하고 명령 팔레트 탭 부제목에서 `JS 모드` 표기를 제거했습니다.

## v0.5.50

- 상단 우측의 `⌘K` 버튼을 **`설정`** 버튼으로 교체하고, 전용 **설정 팝업**을 추가했습니다. (테마·언어 전환, 북마크 바·트래커 차단·HTTPS-Only·사이트별 팝업 허용·JS 호환 모드 토글 스위치, Chrome 가져오기·메모리 회수·업데이트·북마크 동기화, 하단 `빠른 명령·검색 열기` 링크)
- `Cmd+K` / `Ctrl+K` 명령 팔레트를 재정렬하고 동적화했습니다. 자주 쓰는 명령(`닫은 탭 다시 열기`, `새 탭`, `페이지 내 찾기`, `AI 요약`, `번역`, `리더 모드`, `북마크`, `방문 기록`, `현재 탭 닫기` 등)을 앞에 배치하고 드문 기능은 하단으로 분리했으며, 카테고리 필터 칩(`Tab`), 최근 사용 승격, 상태 배지, 검색 점수 정렬을 추가했습니다.
- 팝업·크롬·내장 페이지(`rust://home`, `rust://bookmarks`)에 호버·프레스 전환과 진행 중 다운로드 펄스 애니메이션을 적용하고, 팝업 내 마우스 이동 시 즉시 다시 그리도록 개선했습니다.

## v0.5.49

- 북마크 폴더 팝업에서 항목을 우클릭해도 열린 폴더 목록이 닫히지 않고, 그 위에 컨텍스트 메뉴가 표시되도록 개선했습니다. (`Esc`·`URL 복사`·`삭제` 후에도 목록 유지)
- 북마크 폴더 팝업·명령 팔레트·다운로드 팝업에서 휠/트랙패드 스크롤 시 화면이 즉시 다시 그려지도록 수정하고, `blitz-paint` 오버레이 스크롤바를 활성화했습니다.

## v0.5.48

- 북마크 동기화·가져오기 문구를 명확하게 정리했습니다.
  - 로컬 Chrome 북마크 단방향 가져오기 문구를 `Chrome에서 가져오기`(상태 메시지: `Chrome 북마크 {n}개 가져옴`)로 통일했습니다.
  - 클라우드 동기화 설명에 다른 기기의 Rust Clean Browser와만 동기화되며 Google 계정은 로그인용임을 명시했습니다.
- 북마크 수정·폴더 이름 변경·새 폴더 추가 팝업의 높이가 부족해 하단 버튼 영역이 잘리던 문제를 수정했습니다.
- macOS에서 북마크 우클릭 메뉴·팝업이 화면 좌상단 등 엉뚱한 위치에 뜨던 좌표 계산 오류(`winit 0.31`의 `surface_position()`)를 수정했습니다.

## v0.5.47

- macOS와 Windows의 Rust Clean Browser 간 북마크 동기화를 추가했습니다. Google OAuth 테스트 사용자로 연결할 수 있습니다.
- 새 북마크는 북마크바 맨 뒤에 추가됩니다.

## v0.5.46

- macOS에서 앱 내 업데이트를 실행하면 현재 설치 위치에서 앱을 교체하고 다시 엽니다. 새 앱의 실행 요청이 실패하면 이전 버전을 복원합니다.
- v0.5.45 이하에서 이번 버전으로 올릴 때는 기존 앱이 있는 폴더에 덮어써 주세요. 새 방식은 v0.5.46에서 다음 버전으로 업데이트할 때부터 적용됩니다.

## v0.5.45

- **브라우저 에이전트 강화**:
  - 한 작업에서 최대 25단계까지 진행하고(기존 10단계), 단계를 다 쓰면 끝난 일과 남은 일을 정리해 답합니다.
  - 긴 페이지에서 지금 화면에 보이는 글을 읽고, 버튼과 입력란을 최대 100개까지 인식합니다(기존 55개). 긴 본문은 이어서 읽을 수 있습니다.
  - 웹 검색 동작을 추가했고, `Ctrl+A`나 방향키 같은 키도 누를 수 있습니다.
  - 실패하면 이유를 확인하고 다른 방법을 시도합니다. AI 응답이 한 번 실패해도 작업 전체가 중단되지 않습니다.
  - 여러 도구를 한 번에 쓰면 마지막 결과만 남던 문제와 실패한 명령의 출력이 AI에 전달되지 않던 문제를 수정했습니다.
  - 새 사이트 이동과 PC 파일, 명령 사용 전 확인 절차는 그대로입니다. 단, 새 웹 검색 동작은 Google 검색 페이지를 확인 없이 엽니다.
- **Codex CLI 수정**: 신뢰하는 폴더가 아니라는 이유로 바로 종료되어 답하지 못하던 문제를 고쳤습니다. 모델 목록은 Codex가 실제로 제공하는 목록을 따르며, 추론 강도도 고를 수 있습니다.
- **Gemini(agy) 첫 답변 속도 개선**: 사용자의 MCP 서버가 모두 켜질 때까지 기다리지 않습니다(Windows).
- **모델 목록 갱신**: OpenAI, Anthropic, Gemini API의 기본 모델과 목록을 현재 모델로 바꿨습니다. 종료된 Claude Sonnet 4.5가 기본값이던 문제도 해결했습니다.

*Stronger browser agent: up to 25 rounds (was 10) with a final wrap-up answer, reads the text around the current scroll position, sees up to 100 elements (was 55), continues long text, searches the web, presses key combinations, recovers from failed steps and a failed model reply, and keeps every batched tool result and failed-command output. Confirmation prompts are unchanged, except that the new web search opens Google results without asking. Codex works again outside trusted folders and lists its real models; Gemini (agy) no longer waits for your MCP servers before the first answer (Windows); API model lists and defaults are current.*

### v0.5.44

- Gemini(`agy`)가 웹페이지 내용을 읽는 동안 파일을 쓰거나 터미널 명령을 실행하지 못하도록 거부 규칙을 적용했습니다. 평소 쓰는 `agy` 설정은 바뀌지 않습니다.

*Gemini (`agy`) sessions started by the browser now deny file writes and terminal commands by rule. Your own `agy` settings are unchanged.*

### v0.5.43

- 브라우저 제어 모드에서 Gemini(`agy`)가 모델과 추론 강도 충돌로 바로 실패하던 문제를 수정했습니다. 강도는 모델 이름(Low/Medium/High)으로 고릅니다.
- `agy`에서 없어진 Gemini 3.8 Flash 대신 Gemini Helium (Low)을 자동 제어 모델로 사용합니다.

*Fixed Gemini (`agy`) failing in browser-control mode when the model and effort level conflicted; pick the level through the model. The automatic control model is now Gemini Helium (Low), replacing the retired Gemini 3.8 Flash.*

### v0.5.42

- 비정상 종료 후 창이 중복 복원되거나 여러 창을 동시에 저장할 때 탭이 누락되는 문제를 수정했습니다.
- 창 위치와 크기만 변경해도 세션에 저장합니다.
- 북마크 저장에 실패하면 기존 데이터를 유지하고 오류를 표시합니다.

*Fixed duplicate windows after crash recovery and lost updates during concurrent session saves. Window moves and resizes now trigger saves. Failed bookmark writes preserve the previous state and display an error.*

### v0.5.41

- **북마크바 · 북마크 폴더 · 관리자 수정/삭제/추가 기능**:
  - 북마크바 우클릭 메뉴 확장: URL 칩(**새 탭에서 열기 · 수정… · URL 복사 · 삭제**), 폴더 칩(**이름 변경… · 새 폴더 추가… · 삭제**), 빈 바 영역(**새 폴더 추가… · 북마크 관리자 열기**)
  - 북마크 폴더 팝업에 헤더 새 폴더(`+`) 버튼, 행 hover/선택 인라인 수정·삭제 아이콘, 행 우클릭 메뉴, `F2`(수정)/`Delete`(삭제) 단축키 추가 및 스크롤 시 헤더/푸터 클릭 영역 보호
  - 제목·URL 수정, 폴더 이름 변경, 새 폴더 추가 전용 에디터 대화상자(`Tab` 필드 전환, IME 조합 가드 포함 `Enter` 저장, `Esc` 취소 및 이전 폴더 팝업 복원)
  - 북마크 관리자(`rust://bookmarks`)의 폴더 카드·URL 행에 수정/삭제 버튼과 상단 **새 폴더** 버튼 추가
  *Full bookmark & folder management across the bookmarks bar, folder popups, and bookmark manager: right-click context menus (Open in new tab, Edit/Rename, Copy URL, Add folder, Delete), inline popup row actions, `F2`/`Delete` shortcuts, and an editor dialog popup.*
- **파비콘 시스템 전면 개선**:
  - 캐시 폴더를 `favicons3`로 마이그레이션(기존 `favicons`/`favicons2` 자동 정리), 멀티앱 호스트 15개 및 비기본 포트(`localhost_3000` 등) 캐시 키 분리로 아이콘 덮어쓰기 방지
  - 타 사이트뿐 아니라 같은 도메인 로그인/SSO 서브도메인·경로 리다이렉트 무시, 실패 캐시(`RETRY_AFTER`) 3일 → 6시간 단축 및 페이지 직접 방문 시 즉시 재시도
  - `data:image/*` URI 지원 및 `<style>`이 제거되는 SVG보다 래스터 아이콘 우선 선택
  - JS 모드(WebView2)에서 로그인 쿠키를 포함해 아이콘을 64×64 `<canvas>` PNG로 직접 캡처하고, 최대 4개 병렬 다운로드로 큐 병목 해소
  *Overhauled favicons: `favicons3` cache migration, expanded multi-app host & port-aware cache keys, same-site login/SSO redirect filtering with 6h retry backoff, `data:image/*` URI support with raster preference over SVG, authenticated WebView2 canvas PNG capture, and 4-way concurrent fetching.*

### v0.5.40

- **창·탭 세션 자동 기억 및 복원**:
  - 열려 있던 모든 창(위치·크기 포함)과 탭(URL·제목·JS/리더 모드·확대 배율)을 `session.json`에 자동 저장해 재시작·업데이트·재설치 시 그대로 다시 열림 (비활성 탭은 지연 로딩 유지)
  - 업데이트나 종료로 함께 닫힌 창(15초 이내) 및 강제 종료된 창도 모두 복원하며, 빈 홈/환영 창만 있을 때는 제외
  *Automatically remembers and restores open windows (bounds) and tabs (URL, title, JS/reader mode, zoom) on restart, crash, or update via `session.json`.*
- **Claude / Gemini(`agy`) CLI 로그인 수정 및 자동 반영**:
  - 실제 로그인 명령어로 수정: Claude → `claude auth login`, Gemini(`agy`) → `agy login`
  - 로그인 터미널 종료 시 기존 CLI 워커를 자동 리셋하고 설치 상태와 `agy` 모델 목록을 즉시 재조회 (로그인 전 빈 모델 목록이 캐시에 고정되던 문제 수정)
  *Fixed CLI login commands (`claude auth login`, `agy login`), added login-completion watching with automatic worker reset and `agy` model refresh, and stopped pinning empty model lists.*
- **에이전트 로컬 PC 도구 추가 (`read_file` · `write_file` · `run_command`)**:
  - 웹에서 수집한 자료를 내 PC(`~/Documents/RustCleanBrowser` 기본 작업 폴더)에 읽고 정리·저장하며 터미널 명령을 실행할 수 있음
  - 한 번 허용하면 같은 작업 실행 내에서는 추가 확인 없이 끝까지 자동 진행 (`pc_tools_trusted`), `..` 상위 경로 탈출 차단 및 크기·출력·타임아웃 제한 적용
  *Added `read_file`, `write_file`, and `run_command` agent tools with one-time approval per run, `~/Documents/RustCleanBrowser` default workspace, path-traversal protection, and size/output/timeout caps.*
- **AI 연결 · 설정 UI 단순화**:
  - 프로바이더를 **로컬 CLI**(설치 상태 점 표시)와 **API 키** 두 그룹으로 분리, CLI 연결 카드 간소화, API 폼·모델 목록 축소, `모델 ID 직접 추가` / `제어용 빠른 모델` / `제어 프리셋`을 접이식 **고급 설정**으로 정리
  *Simplified AI settings UI: Local CLI vs API key groups, compact CLI connection card, concise API form, tighter model list, and collapsible Advanced settings.*

### v0.5.39

- **북마크 바 우클릭 메뉴(새 탭에서 열기·삭제) 추가**:
  - 북마크 바의 즐겨찾기 칩을 마우스 오른쪽 버튼으로 클릭하면 **새 탭에서 열기**와 **삭제** 메뉴가 열리며, 폴더 칩은 우클릭으로 **삭제** 가능
  - 삭제 시 북마크 바가 즉시 갱신되며, 열려 있는 북마크 관리 페이지(`rust://bookmarks`)도 함께 업데이트
  *Added a right-click context menu on bookmark bar chips: URL chips offer **Open in new tab** and **Delete**, and folder chips offer **Delete** (also refreshes an open `rust://bookmarks` page).*

### v0.5.38

- **자체 줌을 쓰는 웹 앱에서 Ctrl+휠 / 확대·축소 단축키 양보**:
  - JS 모드 페이지의 `ZOOM_SCRIPT`가 캡처 단계(`capture: true`)에서 무조건 이벤트를 가로채던 문제를 수정해, 표준 브라우저와 동일하게 버블 단계(`capture: false`)에서 `e.defaultPrevented`를 확인한 뒤에만 브라우저 줌을 적용하도록 변경
  - Noah's Press, Figma, Google Maps 등 자체 `Ctrl+휠` / 확대·축소 단축키(`preventDefault()`)를 처리하는 웹 앱에서는 앱 자체 줌이 동작하고, 일반 웹페이지에서는 기존처럼 브라우저 줌이 동작
  - 페이지가 로드 중 `window`에 직접 버블 리스너를 등록하는 경우에도 뒤에 실행되도록 `DOMContentLoaded` / `load` 시점에 리스너를 재등록
  *Yield Ctrl+wheel and zoom keys to JS-mode web apps that call `preventDefault()` (e.g. Noah's Press, Figma, Google Maps) by switching `ZOOM_SCRIPT` from capture phase to bubble phase, checking `e.defaultPrevented`, and re-attaching after `DOMContentLoaded`/`load`.*

### v0.5.37

- **레이저 포인터 HiDPI/배율 좌표 정렬 및 PDF UI 다듬기**:
  - Windows 디스플레이 배율(125%/150% 등)과 줌 배율에서도 레이저 포인터와 궤적이 실제 마우스 커서 위치와 1:1로 정확히 일치하도록 수정 (`width/height: 100%` + `getBoundingClientRect()` 기준 좌표 변환)
  - 레이저/지우개 모드 중 의도치 않은 텍스트 선택·링크 클릭 방지, 포인터 이탈/창 비활성화 시 잔여 커서 정리
  - 형광펜 표시/숨기기 버튼(`👁`) 상태 동기화(`aria-pressed`), 지우개·자동선택 모드 중 형광펜 버튼 오표시 제거, 커스텀 툴바 버튼 크기 정리
  *Fixed laser pointer HiDPI/zoom coordinate offset, blocked accidental text selection/clicks during laser & eraser modes, fixed highlight visibility button state, and tidied custom toolbar button sizing.*

### v0.5.36

- **굿노트 스타일 PDF 필기·발표 기능 강화**:
  - **획 지우개 (`E`)**: 클릭 또는 드래그로 지나가는 필기/형광펜/텍스트를 즉시 삭제 (`Ctrl+Z` 실행 취소 지원)
  - **레이저 포인터 (`L`)**: 발표·강의용 붉은 레이저 포인트와 650ms 잔상 궤적 오버레이
  - **확장된 필기 플로팅 독**: 그리기 8색 팔레트·4단계 두께(`1/3/6/12`)·볼펜(100%)/마커(40%) 투명도 전환, 텍스트 5색·4단계 크기(`12/16/22/30`), 형광펜 표시/숨기기 토글, 모든 도구 공통 실행 취소(`↶`)/다시 실행(`↷`)
  *GoodNotes-style PDF annotator: stroke eraser (`E`), laser pointer (`L`), 8-color ink palette with pen/marker opacity, text color & size controls, highlight visibility toggle, and dock Undo/Redo.*
- **PDF 책갈피 & 전자책 리더 기능**:
  - **페이지 책갈피 (`B` / `Shift+B`)**: 페이지별 책갈피 추가/해제, 인라인 메모 편집, 진행률 바 위 주황색 위치 틱 표시
  - **집중 읽기 모드 (`F`) & 우하단 리딩 HUD**: 툴바를 숨겨 몰입 읽기(상단 마우스 오버 시 잠깐 표시), 현재/전체 쪽·진행률·남은 쪽수 표시 및 클릭으로 빠른 이동
  - **점프 히스토리 (`[` / `]`) & 연녹색 테마 (`Shift+T`)**: 3페이지 이상 이동 시 이전/다음 위치 왕복, 기본·세피아·연녹색·다크 4종 테마
  *E-reader & bookmarks: page bookmarks with notes and progress ticks (`B`/`Shift+B`), focus reading mode (`F`), reading HUD, jump history (`[`/`]`), and Sage paper theme.*
- **안정성 버그 7건 수정**: 읽기 모드 필기 선택 레이스, `pagesloaded` 이전 페이지 복원 레이스, 저장 후 미저장 배지 재점등, `Shift+R` 반시계 회전, `scalechanging` 맞춤 버튼 동기화, 프레젠테이션 모드 진행률 바 숨김 등 해결
  *Fixed 7 stability & UX issues (annotation selection race, last-page resume timing, dirty badge after save, `Shift+R` CCW rotation, fit-button sync, and presentation mode progress bar).*

### v0.5.35

- **PDF 저장 시 원본 파일 덮어쓰기 기본값 고정**: `Ctrl+S` 및 pdf.js 내부 `downloadOrSave()` 호출이 WebView2 기본 다운로드 폴더로 빠지지 않고 항상 원본 로컬 파일 덮어쓰기를 기본으로 실행하도록 수정 (다른 이름으로 저장은 `Ctrl+Shift+S` 또는 별도 버튼 사용)
  *PDF save now always defaults to overwriting the original local file (`Ctrl+S` captured on `window` and `downloadOrSave()` overridden); use `Ctrl+Shift+S` or the Save As button for a new copy.*

### v0.5.34

- **PDF 뷰어 커스텀 스타일 적용(CSP `style-src 'self'` 대응)**: 인라인 `<style>`이 pdf.js 뷰어 CSP에 차단되어 툴바 아이콘 옆 검정 박스가 남고 리더 UI(Fluent 툴바·진행률 바·세피아/다크 테마·플로팅 필)가 적용되지 않던 문제를 동일 출처 `/rcb.css` 서빙으로 근본 해결
  *Fixed PDF viewer custom CSS being blocked by `style-src 'self'` CSP by serving `/rcb.css` same-origin—resolves stray black boxes next to toolbar icons and enables the Fluent toolbar, reading progress bar, themes, and floating pill.*

### v0.5.33

- **PDF 툴바 아이콘 옆 검정 사각형 표시 수정**: 커스텀 SVG 버튼(다른 이름으로 저장, 폭/페이지 맞춤, 두 페이지 보기, 회전, 읽기 테마)에 pdf.js 기본 `::before` 사각형이 함께 그려지던 문제 해결 및 툴바 높이 정렬 개선
  *Fixed stray black squares next to custom PDF toolbar icons (`::before` mask suppression) and aligned toolbar height.*

### v0.5.32

- **JS 모드 탭 세션 유지 개수 제한 해제**: 백그라운드에 일시정지 상태로 유지되는 JS 모드 탭의 최대 5개 제한을 없애, 많은 탭을 오가도 다시 로드되거나 세션이 끊기지 않음 (닫은 탭 메모리 정리도 함께 보강)
  *Unlimited background JS tabs: removed the 5-tab cap on suspended JS-mode WebViews so switching back never reloads or drops your session.*
- **PDF 필기 언제든 선택·삭제 및 덮어쓰기/다른 이름으로 저장**: 읽기 모드에서도 필기(형광펜·그리기·텍스트 등)를 클릭해 바로 선택·삭제할 수 있고, 로컬 PDF는 `Ctrl+S`(또는 저장 버튼)로 기존 파일에 바로 덮어쓰며 `Ctrl+Shift+S`(또는 별도 저장 버튼)로 다른 이름으로 저장 가능
  *PDF annotator upgrades: click any annotation in reading mode to select and delete it anytime; `Ctrl+S` overwrites local PDFs in place and `Ctrl+Shift+S` saves as a new file.*
- **PDF 리더 UI·기능 강화**: Fluent 스타일 툴바·페이지 카드, 상단 읽기 진행률 바, 폭/페이지 맞춤 전환(`W`), 두 페이지 보기(`V`), 시계 방향 회전(`R`), 기본/세피아/다크 리딩 테마(`Shift+T`), 문서별 마지막 읽던 페이지 자동 복원 추가
  *Enhanced PDF reader: Fluent toolbar & page shadows, reading progress bar, fit-width/page (`W`), two-page spread (`V`), rotate (`R`), Default/Sepia/Dark reading themes (`Shift+T`), and last-page resume.*

### v0.5.31

- **네이버페이 결제창 연동 수정**: 쇼핑몰에서 네이버페이 결제창을 띄울 때 결제 결과가 원래 페이지로 전달되지 않아 넘어가지 않던 문제 해결
  *Naver Pay checkout popups now keep their link to the shop page, so the payment result reaches it.*

### v0.5.30

- **화면을 미리 그려 보내는 웹 앱이 제대로 동작**: Prompt Vault처럼 버튼·입력칸이 많고 링크가 거의 없는 앱은 자동으로 JS 모드로 열려, 화면만 보이고 아무것도 안 되던 문제 해결
  *Web apps that pre-render their screen (many buttons and fields, almost no links, e.g. Prompt Vault) now open in JS mode automatically instead of drawing but not working.*

### v0.5.29

- **페이지 로딩이 한 번 더 빨라짐**: 주석이 많은 큰 페이지에서 정리 단계가 다시 절반으로 단축 (위키백과·GitHub -47%), 페이지 제목 찾기는 거의 즉시
  *Faster page loads again: cleaning big pages with HTML comments takes half the time (Wikipedia, GitHub -47%), and finding the page title is near-instant.*

### v0.5.28

- **페이지 로딩이 더 빨라짐**: 페이지를 정리(스크립트·추적 코드 제거)하는 단계가 큰 문서에서 최대 절반으로 단축 (위키백과 문서 -52%, GitHub -39%)
  *Faster page loads: cleaning a page (removing scripts and trackers) takes up to half the time on big documents (Wikipedia -52%, GitHub -39%).*

### v0.5.27

- **macOS에서 Backspace 동작**: 주소창·AI 채팅·명령 팔레트 등 모든 입력칸에서 ⌫ (⌥⌫ 단어 삭제, ⌘⌫ 줄 삭제 포함)가 다시 동작
  *macOS: Backspace (plus ⌥⌫ / ⌘⌫) works again in the address bar and every other text field.*

### v0.5.26

- **macOS에서도 우클릭 페이지 번역**: JS 모드 페이지의 우클릭 메뉴에 "이 페이지 번역" / "원문 보기" 추가
  *macOS: "Translate this page" / "Show original" in the right-click menu of JS-mode pages.*

### v0.5.25

- **우클릭 페이지 번역**: 페이지를 우클릭해 "이 페이지 번역"을 누르면 전체가 번역되고, 같은 메뉴의 "원문 보기"로 되돌림. JS 모드 페이지도 번역 가능 (Alt+T도 동일)
  *Right-click → "Translate this page" translates the whole page (JS-mode pages too); "Show original" restores it.*
- **페이지 모양에 맞춘 로딩 화면**: 검색 결과·동영상·카드 목록·기사 모양으로 표시되고, 은은한 빛이 지나가는 효과
  *The loading placeholder now matches the page (search results, video, card grid, article) with a soft shimmer.*
- **마지막 탭 닫기가 매끄러워짐**: 화면이 잠깐 비었다가 꺼지던 문제 없이 창이 바로 닫힘
  *Closing the last tab closes the window at once, without a blank flash.*

### v0.5.24

- **유튜브 등 동영상 전체 화면이 창 전체를 채움**: 전체 화면 버튼을 누르면 탭·툴바·사이드바 없이 화면 전체로 커지고, Esc로 돌아옴 (Windows)
  *Page fullscreen (e.g. YouTube) now fills the whole screen; Esc exits (Windows).*
- **채팅 첨부 제한 강화**: 페이지가 보내는 파일은 디코딩 전에 20MB 제한을 확인하고, 한 번에 최대 8개까지 첨부
  *Files a page hands to the chat are size-checked before decoding, and at most 8 can be attached at once.*

### v0.5.23

- **창 합치기 시 리더 모드·확대 배율 유지**: 떼어낸 탭을 다른 창의 탭 줄에 놓아 합칠 때 리더 모드와 확대 배율이 그대로 유지됨
  *Merging a torn-off tab into another window keeps its reader mode and zoom.*

### v0.5.22

- **즐겨찾기 드래그 라벨이 페이지 위에서도 보임**: 즐겨찾기를 끌고 페이지 쪽으로 내려가면 라벨이 페이지 뒤로 가려지던 문제 수정. 폴더 드롭다운 위에서도 보이고, 드래그가 끝나면 바로 사라짐
  *The bookmark drag label now stays visible over the page and folder dropdowns.*

### v0.5.21

- **즐겨찾기 바 드래그 개선**: 끄는 동안 라벨이 커서를 따라오고, 놓을 자리에 삽입선이 표시되며, 바 위에서 순서를 바꿀 수 있음. 폴더 위에 잠시 머물면 폴더가 열려 하위 폴더에도 놓을 수 있음
  *Bookmark bar drag: a label follows the pointer, an insertion line marks the slot, the bar can be reordered, and resting on a folder opens it.*
- **탭 드래그 개선**: 탭이 커서를 부드럽게 따라 움직이고, 창 밖으로 끌어내면 바로 새 창이 생겨 커서를 따라옴. 탭 하나짜리 창을 다른 창의 탭 줄에 놓으면 그 창의 탭으로 합쳐짐
  *Tabs slide with the pointer; dragging a tab out opens a window that follows the pointer, and dropping it on another window's tab strip merges it back.*
- **간소한 팝업 창**: 사이트가 여는 팝업 창에 제목과 주소만 표시 (탭·툴바·즐겨찾기 바 없음)
  *Page popup windows show only the title and address.*

### v0.5.20

- **"팝업이 차단되었습니다" 경고 해결**: 팝업을 새 탭·새 창으로 열어 주는데도 사이트가 "팝업을 허용해 주세요"라고 계속 띄우던 문제 수정
  *Sites no longer claim their popup was blocked when it opened in a tab or window.*
- **사이트별 팝업 허용**: 명령 팔레트(`Ctrl+K`) → "이 사이트 팝업 허용". 허용한 사이트는 실제 팝업 창으로 열리고(결제·인증 팝업처럼 원래 페이지와 주고받는 경우도 동작) 개수 제한이 없음. 다시 고르면 해제
  *Per-site "Allow popups on this site" in the command palette.*

### v0.5.19

- **팝업은 새 창으로**: 사이트가 크기를 지정해 여는 팝업(`window.open`)이 새 탭이 아니라 요청한 크기의 새 창으로 열림. 새 창에도 주소창과 위험 파일 다운로드 차단이 그대로 적용됨. 로그인 팝업은 기존처럼 동작하고, 일반 "새 탭에서 열기" 링크는 크롬처럼 새 탭으로 열림
  *Page popups now open as a window of the requested size instead of a tab.*
- **팝업 차단 시 묻기**: 짧은 시간에 팝업이 너무 많이 열려 차단될 때 조용히 버리지 않고, 툴바에 "팝업 차단됨 · 열기" 버튼 표시
  *Blocked popups now show a "Popup blocked · Open" button instead of disappearing.*

### v0.5.18

- **보안 업데이트**: 의존 라이브러리의 알려진 취약점 3건 패치 — 웹 페이지가 중첩된 `blob:` 주소로 브라우저를 멈추게 할 수 있던 문제(url), 깊게 중첩된 PDF를 첨부하면 멈출 수 있던 문제(lopdf), cookie 난수 재사용(cookie)
  *Security: patched three known vulnerabilities in dependencies (url, lopdf, cookie).*

### v0.5.17

- **자동 업데이트 무결성 검증**: 내려받은 설치 파일의 SHA-256을 GitHub가 공개한 값과 비교해, 손상되거나 변조된 파일은 실행하지 않음
  *The updater verifies the installer's SHA-256 against GitHub's published digest before running it.*
- **macOS 자동 업데이트 수정**: macOS에서 Windows 설치 파일을 받으려다 실패하던 문제 수정 — 이제 dmg를 ~/Downloads에 받아 Finder로 열어 줌
  *macOS: the updater now downloads the dmg (not the Windows exe) and opens it.*

### v0.5.16

- **AI 에이전트 도구 메시지도 영어·중국어·일본어로 표시**: 제어 모드에서 "요소를 찾을 수 없습니다", 페이지 내 찾기·PDF 검색·폼 입력 결과 등 작업 카드에 보이던 한국어 메시지를 화면 언어로 표시
  *AI agent tool messages now follow the UI language too.*

### v0.5.15

- **English · 简体中文 · 日本語 UI**: 화면 언어를 영어·중국어(간체)·일본어로도 사용 가능(기존 한국어 포함). 처음엔 OS 언어를 따르고, 명령 팔레트에서 `언어`/`language` 검색 또는 환영 페이지에서 바꿀 수 있음. 페이지 번역(`Alt+T`)은 화면 언어로 번역하고, AI는 사용자의 언어로 답함
  *The UI now speaks English, Simplified Chinese and Japanese (follows your OS language; switch from the command palette or the welcome page).*
- **설치할 때 Chrome 북마크 바로 가져오기**: Windows 설치 프로그램에 "Chrome 북마크 가져오기" 체크박스(Chrome이 있을 때만, 기본 켜짐), macOS 한 줄 설치도 자동으로 가져옴. 북마크가 가장 많은 Chrome 프로필을 가져오며 Chrome 자체는 건드리지 않음. 환영 페이지는 "Profile 1" 대신 Chrome에 설정된 프로필 이름을 표시
  *Import your Chrome bookmarks right from the installer.*
- **중국어 간체 글자가 □로 보이던 문제 수정**: 화면 언어에 맞는 CJK 글꼴을 먼저 사용
- **README 영어로 새로 작성 + 스크린샷**

### v0.5.14

- **macOS에서 CLI 에이전트 로그인·실행 수정**: Finder/Dock으로 실행하면 Homebrew·npm·nvm으로 설치한 `claude`/`codex`/`gemini`/`agy`를 못 찾던 문제 해결(로그인 셸의 PATH 사용). '터미널 로그인' 버튼이 macOS에서는 Terminal.app, Linux에서는 터미널을 열어 로그인 명령 실행

### v0.5.13

- **페이지 위에 파일을 끌어다 놓아도 AI에 첨부(JS 모드 포함)**: JS 모드 페이지에 파일을 놓으면 WebView가 그 파일로 이동해 버리던 대신 AI 채팅에 첨부. AI 창이 닫혀 있으면 열림. Gmail처럼 페이지가 직접 받는 업로드 영역은 그대로 페이지로 감

### v0.5.12

- **파일을 AI 창으로 끌어다 놓아 첨부**: 탐색기에서 파일을 열린 AI 사이드바 위로 끌어다 놓으면 📎로 고른 것처럼 첨부됨(이미지·PDF·텍스트·코드 파일)

### v0.5.11

- **AI 채팅에 파일 첨부**: 입력창 아래 📎 버튼으로 파일을 고르거나, 캡처한 이미지를 `Ctrl+V`로 붙여넣기. 첨부한 파일은 입력창 위에 칩으로 보이고 ×로 뺄 수 있음
  - 이미지(png·jpg·gif·webp·bmp, 한 번에 4개까지): 모든 제공자(API·Claude·Gemini·Codex·Muse)에 그림 그대로 전달
  - PDF·텍스트·코드 파일: 내용을 메시지에 함께 넣어 다음 질문에서도 AI가 파일 내용을 앎
  - 제어 모드에서 첨부 파일 속 주소는 "요청한 사이트"로 치지 않음(파일에 숨긴 지시로 다른 사이트에 가지 않도록)

### v0.5.10

- **AI 창은 탭마다 따로 열고 닫기**: B 탭에서 AI 창을 닫으면 A 탭의 AI 창까지 닫히던 문제 수정. 탭을 옮기면 그 탭에서 열어 둔 상태대로 보이고, 새 탭은 닫힌 상태로 시작. 제어 모드에서 AI가 탭을 옮길 때는 AI 창이 계속 보임

### v0.5.9

- **제어 모드에서도 AI 대화가 탭별로 유지**: 제어 모드로 질문한 뒤 답을 기다리는 동안 직접 탭을 옮기면, 대화가 그 탭으로 따라가고 그 탭에 있던 대화가 사라지던 문제 수정. 이제 AI가 스스로 탭을 옮길 때만 대화가 따라감
- **답변 대신 명령 코드(JSON)가 보이던 문제 수정**: AI가 브라우저 동작을 한 줄로 이어 쓰거나 여러 덩어리로 나눠 보내도 모두 읽어 실행
- **아는 질문엔 바로 답변**: 제어 모드에서 일반 지식 질문에 화면을 이리저리 클릭하지 않고 바로 답함
- **붙여넣기 줄바꿈 정리**: 복사한 글을 붙여넣을 때 Windows 줄바꿈(CRLF)을 일반 줄바꿈으로 바꿔 모든 입력칸에 넣음

### v0.5.8

- **AI 대화는 탭별로**: 탭마다 대화가 따로이고, 새 탭은 빈 대화로 시작. 답변을 받는 중에 탭을 옮기면 그 답변은 원래 탭의 대화로 들어감. 제어 모드에서 AI가 탭을 옮기면 대화도 함께 따라감. 탭을 닫아도 대화는 기록 탭에 남음
- **붙여넣기하면 글이 위로 밀려 안 보이던 문제 수정**: 입력창이 커진 뒤에도 붙여넣기 전 스크롤 위치가 남아 있던 것을 새 크기에 맞게 다시 계산
- **도구만 쓰고 답이 안 나오던 문제 수정**: AI가 도구 결과를 보기 전에 작업을 끝내던 경우, 결과를 본 뒤 한 번 더 답하게 함. 단계 한도에 걸리면 가져온 내용을 답변에 그대로 표시
- **제어 모드에서 "하이" 같은 짧은 인사**는 화면을 읽지 않고 바로 대화로 답변. 첫 상태 표시도 "화면 분석 중" 대신 "생각 중"

### v0.5.7

- **에이전트 작업 상태 표시**: AI가 일하는 동안 "생각 중 (12s)…", "@read_file 실행 중 · note.txt", "응답 작성 중…"을 한 줄로 보여주고, 도구 호출·브라우저 동작을 카드로 쌓아 표시. 답변이 끝나면 "도구 N개 사용 ›"로 접혀 남고 걸린 시간도 표시(대화와 함께 저장). Gemini·Claude CLI는 실제 도구 사용을 실시간으로 표시
- **브라우저 에이전트 전용 도구 (제어 모드)**
  - `find_in_page`: 페이지에서 글자를 찾아 그 위치로 이동하고 일치한 곳을 요약
  - `read_tab`: 탭을 옮기지 않고 다른 탭 내용 읽기(허용하지 않은 사이트는 먼저 확인)
  - `pdf_page` · `pdf_search`: 열어 둔 PDF의 특정 쪽 읽기, 전체 검색 후 첫 위치로 이동
  - `fill_form`: 입력란 여러 개를 한 번에 채우기(제출은 하지 않음)
  - `bookmarks_search` · `history_search`: 북마크·방문 기록에서 찾기
  - `cite`: 현재 페이지 인용문(APA·IEEE·MLA·발표자료)
  - `wait_for_network_idle`: 페이지 로딩이 끝날 때까지 대기
  - `screenshot`: 보이는 화면을 이미지로 넘겨 표·차트를 읽게 함(모든 제공자: API는 이미지로, Claude CLI는 이미지 블록으로, Gemini(agy)는 파일로 열어 봄, Codex·Muse는 `--image`)
- **탭을 옮겨도 보던 페이지 유지**: 최근에 본 일반 탭 3개는 돌아오면 그대로(스크롤·펼친 내용·입력값 유지). 그보다 오래된 탭은 예전처럼 메모리 해제
- **창끼리 대화 기록을 덮어쓰던 문제 수정**: 여러 창에서 AI를 쓰면 마지막에 저장한 창이 다른 창의 대화를 지우던 문제. 저장 전에 다시 읽어 합치고, 기록 탭은 열 때마다 새로 읽음
- **붙여넣기 직후 입력창 첫 줄이 잠깐 안 보이던 문제 수정**
- **제어 모드 답변 정리**: 답변 맨 위에 붙던 "실행한 브라우저 제어 / OK: 요소 [10] 클릭…" 목록을 없애고 접히는 동작 카드로 옮김. 클릭·입력한 요소는 번호 대신 화면에 보이는 이름으로 표시(예: `"다음 페이지"[10] 클릭`)

### v0.5.6

- **AI 사이드바 헤더 버튼이 안 눌리던 문제 수정**: 대화가 길어져 목록이 스크롤되면 새 대화·기록·설정·닫기 버튼이 반응하지 않던 현상. 스크롤된 메시지가 클릭을 가로채고 있었음
- **대화 / 기록 / 설정 탭**: 헤더의 탭으로 전환, 설정은 사이드바 전체 화면을 사용(입력 중이던 글은 유지)
- **API 키 입력 마스킹**: 입력하는 글자 수만큼 `•`로 표시(이전엔 빈칸처럼 보였음)
- **사용 가능한 모델만 표시**: API 제공자는 키로 실제 모델 목록(`/models`)을 불러와 그것만 보여줌. 못 불러오면 이유와 함께 기본 목록 표시
- **모델 선택·추가 UI 정리**: 목록 하나에서 클릭으로 선택, 목록에 없는 ID는 아래 칸에 입력하면 추가와 동시에 선택
- **컨텍스트 표시와 대화 압축 (API)**: 입력창 아래 사용량 링(70% 주황·90% 빨강)과 `대화 압축` 버튼. 압축하면 지금까지의 대화를 요약 카드로 정리하고, 이후 요청엔 요약과 새 대화만 전달. API 요청은 최근 8개 대신 마지막 압축 이후 대화를 모델 한도 안에서 전달
- **Muse CLI 지원**: 제공자에 Muse 추가(spark 1.3·1.2, ember 1.0), effort 조절 가능
- **입력창 자동 줄바꿈**: 긴 문장이 자동으로 줄바꿈될 때도 입력창이 커져 윗줄이 가려지지 않음
- **폰트**: 화면 전체와 리더 모드를 KoPubWorld돋움 우선으로(설치된 경우)
- 답변 아래 "드래그해서 일부만 선택 → Ctrl+C" 안내 문구 제거(드래그 복사 기능은 그대로)

### v0.5.5

- **자동 업데이트**: 하루 1회 GitHub 릴리스 확인, 새 버전이 있으면 상단 툴바에 `업데이트 vX.Y.Z` 버튼 표시 → 클릭 한 번으로 설치 파일 다운로드·실행. 명령 팔레트에서 “업데이트 확인” 즉시 확인·“이 업데이트 건너뛰기” 가능
- **첫 실행 환영 페이지**: 설치 후 첫 실행에 Chrome·Edge·Whale 북마크 가져오기를 물어보고, 선택한 프로필만 가져옴(기존 silent 자동 가져오기는 첫 실행에만 멈춤)
- **모델은 사용 가능한 것만 표시**: 설치된 CLI·키가 저장된 API(또는 로컬 Ollama)만 제공자 목록에 표시. 항상 현재 사용 중인 제공자는 유지
- **API 연결 테스트**: 저장 버튼 옆 “연결 테스트”로 endpoint·키·모델을 1-토큰 요청으로 즉시 검증(저장 후 자동 1회 실행 포함)
- **같은 endpoint에 모델 여러 개**: API 제공자 설정에서 모델 ID를 여러 개 등록하고 모델 선택에서 고르기(최대 20개, 삭제 시 선택 중이면 기본값으로 복귀)
- **페이지 버튼 수정**: 내부 페이지(`rust://…`)에서는 페이지 포함 버튼이 비활성화 표시되고 클릭해도 저장된 설정이 뒤집히지 않음
- **API 오류 대응 강화**: SSE 형식이 달라도(`data:` 행이면) 스트리밍으로 읽고, 스트리밍 요청에 빈 200으로 답하는 endpoint는 일반 JSON으로 1회 재시도

### v0.5.4

- **AI 어시스턴트: Gemini로 이름 정리**: `agy` 기반 에이전트가 설정·목록에 "Gemini"로 표시, 예전 `gemini` CLI 항목은 제거(기존 설정은 자동 이전). 내부 `agy` 바이너리·저장 모델은 그대로
- **Effort(추론 강도) 조절**: Gemini·Claude 에이전트 설정에서 자동/낮음/중간/높음 선택. 자동은 제어 모드에서만 낮음으로 동작
- **API 답변 스트리밍**: OpenAI 호환·Anthropic·Gemini API가 도착하는 대로 화면에 표시(SSE), 미지원 서버는 기존처럼 통째로 표시. API 경로는 CLI 없이 HTTPS+JSON 직통
- **API 키 마스킹 표시**: 저장된 키가 `••••••뒤4자리`로 보여 저장 여부 확인 가능(비밀키 전체는 절대 표시 안 됨)
- **PDF는 항상 필기 모드**: PDF를 열면 바로 주석 편집기(형광펜·그리기·메모·저장)로 열림, 일반 뷰어 전환 버튼·`Alt+E` 제거
- **채팅창 정리**: 입력 박스 경계가 은은하게 보이도록(다크모드 번쩍임 없음), `Shift+Enter` 줄바꿈 시 윗줄이 가려지던 문제 수정

### v0.5.3

- **부드러운 스크롤 (Clean 모드·AI 사이드바)**: 마우스 휠 한 칸이 뚝 끊기지 않고 약 0.12초 동안 미끄러지듯 감속하며 이동(크롬·엣지 방식). 휠을 빠르게 연속으로 돌리면 이어서 쭉 미끄러지고, 반대로 돌리면 즉시 방향 전환
- **스크롤 양을 Windows 설정에 맞춤**: "한 번에 스크롤할 줄 수" 설정을 따라 한 칸에 약 100px(기본 3줄) 이동, 이전에는 20px라 답답했음
- **키보드 스크롤도 부드럽게**: PageUp/PageDown·Space·방향키·Home
- 정밀 터치패드는 이미 부드러운 입력이라 그대로 유지, JS 모드는 기존처럼 WebView2의 부드러운 스크롤 사용

### v0.5.2

- **페이지 열기·탭 닫기 때 홈 화면이 잠깐 비치던 문제 수정**: JS 모드(WebView2) 창이 사라지거나 새로 뜨기 직전, 그 아래 남아 있던 예전 화면(주로 홈)이 보이던 현상. 이제 그 자리에 즉시 다시 그리고, JS 모드 페이지가 그려지기 전까지 페이지 스켈레톤 표시
- **애니메이션 약 35% 더 빠르게**: 등장 0.1~0.14초, 누름 반응 0.06~0.08초, 로딩 완료 표시 0.22초, AI 답변 타이핑 약 0.45초

### v0.5.1

- **더 빠르고 경쾌한 UI**: 버튼·탭·북마크·채팅 칩을 누르면 즉시 눌리는 반응, 새 탭·팝업(명령 팔레트·자동완성·다운로드·찾기)·사이드바·설정/기록 패널·새 채팅 메시지가 짧게 톡 올라오며 등장, 홈 화면 구역이 차례로 나타남. 모든 움직임을 0.09~0.2초 감속 곡선으로 통일(Windows "애니메이션 줄이기" 설정 시 꺼짐)
- **로딩 스켈레톤**: 새 탭·잠든 탭 깨우기 등 화면이 비는 동안 스피너 대신 페이지 모양 스켈레톤 표시(빠른 로딩에선 깜빡이지 않음), AI 답변 대기 중에도 답변 모양 스켈레톤
- **로딩바**: 진행 애니메이션이 빨라지고, 완료 시 끝까지 차오른 뒤 사라짐
- AI 답변 타이핑 효과 약 0.7초로 단축

### v0.5.0

- **AI 어시스턴트 사이드바 (`Ctrl+Shift+I`)**: 현재 웹페이지를 읽고 요약·번역·질의응답. 로그인된 로컬 CLI(AGY·Claude·Gemini·Codex) 또는 직접 API(OpenAI 호환/Ollama·Anthropic·Gemini) 선택
  - 답변 타이핑 효과, 드래그로 원하는 부분만 선택해 `Ctrl+C` 복사, 코드 블록·답변 전체 복사, 다시 생성
  - `Shift+Enter` 줄바꿈(입력창 자동 확장), 설정에서 글자 크기 조절
  - **대화 기록 저장**: 대화가 이 PC에 자동 저장(Windows는 DPAPI 암호화), 기록 목록에서 불러오기·개별 삭제·전체 삭제
  - **브라우저 제어 모드**: AI가 JS 모드 페이지를 클릭·입력·이동·표 추출. 웹페이지에 숨긴 지시로 다른 사이트에 데이터를 보내지 못하도록, 열려 있지 않거나 요청에 없는 사이트로 이동할 땐 허용 여부를 물음. 로컬 CLI는 빈 작업 폴더·읽기 전용 모드로 실행
- **화상회의·음악이 탭 전환으로 끊기던 문제 수정**: 카메라·마이크 사용 중이거나 소리를 재생 중인 JS 모드 탭은 절전·해제하지 않음(탭에 `LIVE` 표시)
- **Clean 모드 유지 개선**: 로그인 상자나 "JavaScript를 켜세요" 문구만 있는 일반 페이지가 JS 모드로 바뀌던 문제 수정, 자동 감지된 사이트를 영구히 JS 모드로 기억하지 않음(직접 JS 모드로 전환한 사이트만 기억)
- 폼 전송(POST) 실패 시 같은 주소를 JS 모드로 다시 열지 않음, 한글 IME 조합 중 캐럿 위치 수정

### v0.4.9

- **탭을 끌어 새 창으로 분리**: 탭을 탭 영역 밖으로 드래그하면 놓은 위치에 새 창으로 열림(JS/리더 모드·줌·창 크기 유지), 탭이 하나뿐이면 창 이동. `Ctrl+N` 새 창
- **다운로드 지원 + 다운로드 패널**: 일반 파일 다운로드 허용(실행 파일·스크립트·디스크 이미지 등은 계속 차단). 툴바 다운로드 아이콘·배지, `Ctrl+J` 패널에서 상태·크기 확인, 열기, 폴더에서 보기, 목록 지우기
- **회사 SSO(Okta 등) 로그인 수정**: Clean 모드에서 JS 모드로 자동 전환될 때 중간 리다이렉트 주소 대신 원래 주소를 열어, 로그인 콜백 500 오류가 나던 문제 수정. Okta/Auth0 로그인 SDK 감지 추가
- **주소창 수정**: JS 모드 페이지를 보다가 주소창을 클릭할 때 캐럿·포커스가 어긋나던 문제, 긴 주소에서 클릭 시 단어 선택·가로 스크롤이 튀던 문제, 한글 입력(IME) 조합 중 Enter가 먼저 제출되던 문제 수정
- **보안 강화**
  - `.pdf` 주소가 `.exe` 파일을 내려보내면 실행 파일 차단을 건너뛰던 문제 수정
  - 외부 페이지가 `rust://` 내부 주소(방문 기록 삭제 등)로 이동하지 못하도록 차단(JS 모드 포함)
  - 페이지가 읽을 수 있는 로컬 파일을 파비콘 캐시로 제한(쿠키·방문 기록 파일 접근 차단)
  - 일부 빌드 환경에서 저장된 로그인 쿠키를 읽지 못할 수 있던 문제 예방
- 내부: JS 모드 뒤로/앞으로 기록 어긋남, 리더 모드 본문 추출 중첩 처리 등 안정성 수정

### v0.4.8

- **JS 모드(WebView2)에서 확대/축소 수정**: Ctrl+스크롤·핀치·`Ctrl++`/`Ctrl+-`/`Ctrl+0`이 JS 모드 페이지에서 전혀 동작하지 않던 문제 수정 (WebView2 기본 줌이 꺼져 있었음). 이제 탭별 줌 배율이 주소창 표시·탭 전환과 동기화됨. 로컬 `.html` 페이지에서도 동작
- 내부: `file://` 페이지의 WebView→앱 IPC 메시지가 버려지던 wry 문제 패치

### v0.4.7

- **Ctrl+스크롤 확대/축소**: 마우스 휠(트랙패드 핀치 포함)로 페이지를 10%씩 확대·축소 (Clean 모드, macOS는 Cmd+스크롤)

### v0.4.6

- **로그인 쿠키 암호화 저장**: Windows에서 `cookies.json`을 DPAPI로 사용자 계정에 묶어 암호화(그 외 플랫폼은 파일 권한 0600). 기존 평문 파일은 그대로 읽히고 다음 저장 때 암호화됩니다 (이전 버전으로 되돌리면 암호화된 쿠키를 읽지 못해 다시 로그인해야 함)
- **HTML 살균 강화**: 따옴표 안의 `>`로 `onclick` 등이 걸러지지 않던 문제, 공백/엔티티로 위장한 `javascript:` URL, 닫히지 않은 태그가 살균 없이 통과하던 문제 수정
- 단일 인스턴스·PDF 토큰을 OS 난수(CSPRNG)로 생성, 내부 캐시 크기 상한, 번역은 비공식 Google 엔드포인트라 실패할 수 있음을 README에 명시
- 내부: PR용 CI(fmt·clippy·test) 추가, clippy 경고 전부 해소, 코드 포맷 통일

### v0.4.5

- **로컬 HTML 앱 호환**: `file://`로 연 `.html`에 실행되는 스크립트나 `onclick` 핸들러가 있으면 자동으로 JS 모드로 열기 (Clean 모드가 스크립트를 제거해 빈 화면/버튼 먹통이던 문제 수정)

### v0.4.4

- **PDF 지원 대폭 강화**
  - `.pdf` 주소·로컬 파일·확장자 없는 PDF 응답을 WebView2 내장 뷰어(검색·확대/축소·회전·인쇄·저장·목차)로 자동 열기, 뷰어 저장은 다운로드 폴더로(그 외 다운로드는 계속 차단)
  - **PDF 필기 모드**: 툴바 `필기` 버튼 / 팔레트 / `Alt+E` → 내장 pdf.js 편집기로 전환해 형광펜·손글씨(그리기)·텍스트 메모·이미지 삽입, 주석이 포함된 PDF로 저장 (PDF 내 JavaScript 비활성)
  - 설치 시 `.pdf` 연결 프로그램 후보 등록
- **파일/URL 실행 시 새 탭**: 이미 브라우저가 열려 있으면 `.html`/PDF를 열 때 새 창 대신 기존 창의 새 탭으로 열림
- **한영 번역 (`Alt+T`)**: 한글 페이지는 영어로, 그 외는 한국어로 자동 방향 감지 번역, 다시 누르면 원문 복원 (본문이 Google 번역으로 전송됨, Clean 모드 전용)
- **소셜 로그인 빈 화면 보강**: Google/Microsoft/Apple/Kakao/Naver 로그인 팝업(`window.open`)을 실제 팝업 창으로 열어 `window.opener` 연동 유지, 로그인 SDK가 들어간 페이지는 자동으로 JS 모드로 열기
- **출처 복사**: 팔레트에서 `출처`/`인용`/`cite` → IEEE · APA 7 · 발표자료 · MLA 9 형식 인용문을 클립보드로 복사 (v0.4.3)

### v0.4.3

- 출처 복사 (IEEE · APA 7 · 발표자료 · MLA 9) 및 v0.4.2 보안·안정성 변경 사항 포함 (아래 v0.4.2 참고)

### v0.4.2 (v0.4.3에 포함되어 배포됨)

- **보안 하드닝**
  - 서브리소스 `file://` 읽기 차단(앱 데이터 dir 격리, `..` 우회 차단), 페이지 발신 로컬 파일 내비게이션 차단
  - WebView 다운로드 기본 거부 + 토스트 알림, 비밀번호 자동저장 OFF(벤더 패치), 일반 자동완성 OFF
  - IDN 호모그래프 경고(주소창 아이콘+툴팁, 내비게이션 토스트), HTTPS-Only 모드(팔레트 토글)
  - 혼합 콘텐츠 자동 업그레이드(`src`/`action`/`<link href>`), 서브리소스 실패 카운트 홈 표시
  - XSS 살균 강화(`on*`·`javascript:` 제거, Reader·SVG 캐시 포함), 파비콘 크기 상한·원자 저장
- **안정성 수정**: 백그라운드 탭 로드 버림 수정, 파비콘 큐 stall 방지, fragment 히스토리 기록, 쿠키/히스토리 저장 실패 시 데이터 보존
- **아이덴티티**: 브랜드 컬러 통일(보라 계열 제거), 포커스 링·`prefers-reduced-motion` 대응

### v0.4.1

- **안정성 및 버그 수정 패치**
  - **종료 및 데이터 보존**: 마지막 탭을 닫아 종료할 때도 방문 기록·쿠키가 정상 저장되고 렌더러가 안전하게 정리되도록 수정 (`bookmarks.json` 원자적 저장 포함)
  - **히스토리·JS 모드 전환 개선**: Blitz ↔ WebView2(JS 모드) 간 뒤로/앞으로 가기(`can_go_back` / `can_go_forward` 연동), 새 URL 이동 시 `js_mode` 고착 해제, 새 탭·닫은 탭 복원(`Ctrl+Shift+T`) 모드 일치 및 WebView 줌 배율 동기화
  - **창·입력·찾기 바 안정화**: 닫히거나 교체된 팝업 창 지연 이벤트 오라우팅 차단, 문서 변경 시 페이지 내 찾기(`Ctrl+F`) 매치 재계산 및 WebView 선택 해제, 크롬 클릭 후 키보드 스크롤 먹통(`chrome_focused`) 수정, 창 포커스 이탈/마우스 릴리스 시 드래그 고착 방지, 자동완성 `Alt+Enter` 새 탭 동작 및 IME 조합 중 조기 제출 방지
  - **UI·파서·네트워크 보완**: 자동완성·방문 기록에서 `threads.net`/`twitch.tv` 등 도메인 앞글자 잘림 수정, 혼합 유니코드 하이라이트 안전 처리, HTML `<meta charset>` 스니핑 및 중첩 태그/리더 모드 `<form>` 래퍼 파싱 개선, 팝업 파비콘 리드로우·주소창 캐럿 위치 보존, `blitz-net` HTTP 타임아웃 및 응답 전달 후 wake 순서 보정

### v0.4.0

- **모던 UI/UX 대폭 강화 (Fluent 2 + Material 3 + Arc/Zen 스타일)**
  - **크로스플랫폼 벡터 SVG 아이콘**: Windows·macOS 전반에서 동일한 선명한 1.5px 벡터 아이콘 적용 및 Pretendard/Segoe UI Variable 기반 한국어 CJK 타이포그래피·`tabular-nums` 정비
  - **레이어드 탭 스트립 & 상단 툴바**: 절전 탭 시각 구분, `JS`/`R` 모드 배지, 호버 시 닫기 버튼 강조, 2px 상단 로딩 프로그레스 바, 자동 소멸 상태 알림 토스트(`status_note`), 접을 수 있는 북마크 바(`Ctrl+Shift+B`)
  - **커맨드 팔레트 (`Ctrl+K` / `Ctrl+Shift+P`)**: 열린 탭 전환, 브라우저 명령 실행, 테마 순환(시스템/라이트/다크), 북마크·방문 기록 통합 검색
  - **페이지 내 찾기 (`Ctrl+F`)**: Blitz 문서 실시간 매치 카운트(`1 / N`) 및 스크롤 이동·텍스트 하이라이트, JS 모드 `window.find` 연동
  - **향상된 주소창 자동완성 & 링크 미리보기**: 열린 탭 후보·일치어 강조·카테고리 배지, 페이지 내 링크 호버 시 좌하단 URL 프리뷰 필 표시
  - **리더 모드 (`Alt+R`) 강화**: 라이트/세피아/다크 테마, 글자 크기(`14~24px`), 고딕/명조 서체, 본문 폭(`56/66/78ch`) 조절, 예상 읽기 시간 표시
  - **Bento 새 탭 대시보드(`rust://home`) & 방문 기록 타임라인(`rust://history`, `Ctrl+H`)**: 메모리 비교 게이지, 최근 방문 기록 카드, 북마크 개별 삭제 지원, 오류 페이지에서 `JS 모드로 열기` 원클릭 복구
  - **JS 모드 백그라운드 절전 & 한글 입력기(IME) 개선**: 최대 5개 WebView2 백그라운드 일시 중지(`TrySuspend`)·즉시 복원, 한/영 IME 포커스 전환 안정화, 가운데 클릭 새 탭/탭 닫기 지원

### v0.3.0

- **주소창 자동완성**: 입력하는 동안 방문 기록·북마크에서 후보를 드롭다운으로 표시
  - ↑↓ 선택, Enter 이동, Esc 닫기, 클릭(Ctrl+클릭은 새 탭)
  - 주소 앞부분이 일치하면 첫 후보를 미리 선택(인라인 자동완성)
  - 방문 기록 저장(`history.json`, 최대 5000개) — 기록은 이번 버전부터 쌓입니다

### v0.2.1

- 마우스를 창 아래쪽(짧은 페이지의 빈 영역)으로 내리면 포인터가 사라지던 문제 수정
- 내부 코드 정리(불필요한 필드·중복 코드 제거, 동작 변화 없음)
- 릴리스 빌드 파이프라인을 최신 GitHub Actions(Node 24)로 갱신

### v0.2.0

- **새 앱 아이콘**: 모던한 스퀴클 디자인
- **탭 전환 시 새로고침 감소**: 가장 최근 JS 탭 1개는 WebView를 숨겨 두어 돌아오면 즉시 표시
- **주소창 기본 검색 Google**로 변경
- **사이트 아이콘 정확도 개선**: 각 서비스가 선언한 고유 아이콘 사용(SVG 지원, Confluence/Jira 등 구분, 로그인된 JS 페이지 아이콘 반영)
- **주소창 입력 시 경고음 제거**(JS 탭 이후 키 입력마다 '띵' 소리 나던 문제)
- 높은 화면 배율(125%/150%)에서 JS 배지·메모리 버튼 테두리가 끊겨 보이던 문제 수정

## 다운로드 / Download

| 플랫폼 | 파일 | 설명 |
| --- | --- | --- |
| Windows 10/11 (x64) | `RustCleanBrowser-Setup-*-x64.exe` | **설치 파일 (권장)** — 시작 메뉴·바탕화면 아이콘, 제거 프로그램 등록, 관리자 권한 불필요 |
| Windows 10/11 (x64) | `RustCleanBrowser-*-windows-x64-portable.zip` | 설치 없이 압축 풀고 실행 |
| macOS 11+ (Apple Silicon) | `RustCleanBrowser-*-macos-arm64.dmg` | DMG를 열고 앱을 Applications로 드래그 |

## 주요 기능

- 탭 전환 시 비활성 탭 메모리 즉시 해제, 새 탭 ~60 MB
- 방문했던 페이지는 디스크 캐시에서 즉시 표시 후 백그라운드로 최신화 (stale-while-revalidate)
- 로그인 유지: 쿠키 디스크 저장, 회사 계정(Entra ID) SSO (비밀번호 자동저장은 보안상 비활성화)
- 사이트 파비콘, 라이트/다크 모드, 프레임리스 최신 UI
- 트래커·광고 차단, 리더 모드, JS가 필요한 사이트는 자동으로 JS 모드(WebView2/WKWebView)

## 처음 실행 시 경고 안내

이 빌드는 코드 서명이 되어 있지 않습니다.
- **Windows SmartScreen**: "Windows의 PC 보호" 창에서 **추가 정보 → 실행**을 누르세요.
- **macOS Gatekeeper**: **시스템 설정 → 개인정보 보호 및 보안 → 그래도 열기**를 누르거나, 터미널에서
  `xattr -dr com.apple.quarantine "/Applications/Rust Clean Browser.app"` 를 실행하세요.

License: MIT
