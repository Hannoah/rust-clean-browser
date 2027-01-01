# 동적 모던 UI 업그레이드 + 크롬 핵심 기능 풀 패키지 (설계)

**Date**: 2027-01-02  
**Target**: `rust-clean-browser` (`v0.5.65` → 다음 마이너/패치 릴리스)  
**Scope**: 프로젝트 (대규모 — UI 모션·스타일 전면 다듬기 + 크롬 핵심 기능 6종)

## 1. 의도와 배경

사용자는 현재 `v0.5.65`의 전반적인 UI를 더 **동적이고 모던하게** 다듬고, **크롬 주요 기능을 풀 패키지로 추가**하길 원한다.  
이전 세션에서 확인한 바:
- 탭 고정·복제·닫은 탭 복구·우클릭 메뉴, 번역, 인쇄, 확대/축소, 검색엔진 선택, 페이지 내 찾기, 방문 기록, 다운로드, 읽기 모드, 설정 팝업, 명령 팔레트는 이미 구현되어 있다.
- 반면 **시크릿 창**, **인터넷 사용 기록 삭제**, **탭 음소거**, **전체화면 단축키**, **탭 그룹**, **읽기 목록**이 없다.
- 기존 `THEME_CSS`는 깔끔한 `Neutral Paper & Obsidian` + 코발트 토큰 체계를 갖고 있으나, 상태 전환 피드백·주소창 URL 복사·카드/리스트 계층·스태거 진입 등 동적 완성도를 더 끌어올릴 여지가 크다.

## 2. 목표 / 비목표 / 안티목표

### 목표
1. **동적·모던 UI 완성도 향상**: 기존 상단 크롬 단순화 기조(`v0.5.50`~`v0.5.51`)를 해치지 않으면서 표면 깊이, 타이포/간격 리듬, 일회성 모션, 포커스·호버·완료 피드백을 전반적으로 업그레이드한다.
2. **크롬 핵심 기능 6종 추가**:
   - 시크릿 창 (`Cmd+Shift+N` / `Ctrl+Shift+N`)
   - 인터넷 사용 기록 삭제 (`Cmd+Shift+Delete` / `Ctrl+Shift+Delete`)
   - 탭 음소거 (스피커 배지 클릭 / 탭 우클릭 메뉴)
   - 전체화면 토글 (macOS `Cmd+Ctrl+F`, Windows/Linux `F11`)
   - 탭 그룹 / 컬러 태그 (생성·이동·이름/색상 변경·접기/펼치기·세션 저장)
   - 읽기 목록 (`rust://reading-list`)
3. **기존 강점 보존**: 낮은 메모리 사용량, Clean/JS 하이브리드 구조, 4개 국어(ko/en/zh/ja) 완전 번역, 기존 테스트 무회귀.

### 비목표
- `backdrop-filter` 등 Blitz가 지원하지 않는 CSS 효과에 의존하지 않는다.
- 상단 툴바에 중복 아이콘을 다시 잔뜩 올리지 않는다(보조 기능은 `⚙ 설정`, `Cmd+K` 명령 팔레트, 우클릭 메뉴에 집약).
- 동기화 서버(`sync-server`) 스키마 변경을 통한 읽기 목록·탭 그룹 기기 간 동기화는 이번 범위에 포함하지 않는다(로컬 저장 우선).
- 비밀번호 관리자·확장 프로그램·Chrome Web Store 호환성은 포함하지 않는다.

### 안티목표 (기술적으로 동작해도 실패로 간주)
- **상시 보이는 UI 요소에 무한 CSS 애니메이션을 넣어 `doc.is_animating()` 60fps 루프를 계속 돌리는 것** (배터리/CPU 낭비).
- 시크릿 창이 방문 기록·세션·쿠키·페이지 캐시·`js_hosts`·`palette_recent`·다운로드 목록을 디스크에 남기는 것.
- 새로 추가한 UI 문자열이 `src/i18n_table.rs`에서 빠져 `i18n::tests::every_key_is_translated`가 깨지는 것.
- 기존 `Cmd+C/V/X/A/Z` 복붙 수정(`vendor/wry` Edit 메뉴 + `src/events.rs` IME 정규화)을 되돌리거나 깨뜨리는 것.

## 3. 제약사항

- **Blitz 렌더링 제약**: `backdrop-filter` 미지원. `transition`, 일회성 `@keyframes`, `transform`, `opacity`, `box-shadow`, `linear-gradient`를 사용한다.
- **절전 모션 원칙**: 무한 애니메이션은 로딩 스피너·진행 중 다운로드 도트·진행 바 같은 **일시적 상태**에만 쓴다. 나머지는 짧은 `transition`(60~140ms) 및 `enter_attrs` 기반 일회성 진입(`rb-rise`, `rb-drop`, `rb-tab-in`, `rb-slide-l`)을 사용한다.
- **다국어(i18n)**: 모든 새 `tr!("…")` / HTML `⟦…⟧` 키는 `src/i18n_table.rs`에 `(ko, en, zh, ja)` 4개 언어 행으로 추가한다.
- **macOS `WKWebView` 단축키**: 새 브라우저 단축키를 추가할 때는 `src/app/navigation.rs`의 `macos_shortcut_key()`와 `src/app/input.rs`의 `ctrl_shortcut()`을 함께 갱신한다.
- **의존성**: 새 Cargo 크레이트를 추가하지 않는다.
- **로컬 재빌드**: macOS 로컬 패키징 시 `RCB_BOOKMARK_SYNC_URL="$(gh variable get RCB_BOOKMARK_SYNC_URL)"`를 넘겨 북마크 동기화가 비활성화되지 않게 한다.
- **창 아키텍처**: 이 브라우저는 창 1개 = 프로세스 1개(`--new-window` 스폰) 구조다.

### 3.1 빌더 리뷰 확정 결정 (구현 기준)
- **시크릿 창 완전 격리**: `--incognito` 창은 `single::listen`, `single::listen_window`, `mcp::start`를 실행하지 않으며, 내부에서 연 `window.open` 팝업과 떼어낸 탭에도 `--incognito`를 상속한다. `history`(`record`·`set_title`), `session`, `cookies`, `page_cache`, `favicon`, `js_hosts`, `palette_recent`, `downloads`, `reading_list`, AI `chat_history.json` 디스크 쓰기 및 북마크 동기화 쓰기를 모두 건너뛴다.
- **탭 그룹 드래그·키보드 동작**: 일반 탭을 그룹 내부로 드래그하면 해당 그룹에 합류, 그룹 탭을 그룹 경계 밖으로 드래그하면 그룹 해제한다. `tab_slots()`는 보이는 슬롯과 실제 `self.tabs` 인덱스를 함께 매핑한다. `duplicate_tab`은 원본 그룹을 상속한다. `Cmd/Ctrl+Tab`·`Cmd/Ctrl+1..9`로 접힌 그룹 탭에 도달하면 자동으로 펼친다. `.tab-grp` 칩 자체 드래그는 이번 범위에서 제외한다(클릭=접기/펼치기, 우클릭=그룹 메뉴).
- **`ClearData` WebView 정리**: `wry::WebView::clear_all_browsing_data()`는 이미 양 플랫폼에 존재하므로 **쿠키 및 사이트 데이터** 체크 시에만 호출한다(체크박스 라벨에 JS 웹뷰 캐시/저장소 포함 사실을 명시). **캐시만** 체크한 경우에는 Blitz `HtmlCache`·`page_cache`·`favicon`만 비우고 WebView 쿠키를 건드리지 않는다. 열려 있는 JS WebView가 없으면 디스크 쿠키 파일 삭제 + 메모리 jar 초기화 후 JS 사이트 데이터는 JS 탭에서 삭제 가능하다는 토스트를 표시한다.
- **macOS `Cmd+Ctrl+F` 전체화면**: 기존 `Edit` 메뉴 패치를 건드리지 않고 `vendor/wry/src/wkwebview/class/wry_web_view.rs`의 `performKeyEquivalent:`를 최소 확장해 `Cmd+Ctrl+F`(keyCode 3)를 `key_equivalent_handler`로 전달한다(전 플랫폼 `win.set_fullscreen(Borderless(None))` 통일).

## 4. 검토한 접근 방식 (Approaches)

| 방안 | 내용 | 트레이드오프 |
| --- | --- | --- |
| **A. 집중형** | 모션·표면 퀄리티 업그레이드 + 핵심 기능 3종(시크릿, 데이터 삭제, 음소거/전체화면) | 변경 범위와 회귀 위험이 작지만, 탭 그룹·읽기 목록은 다음 단계로 미뤄짐. |
| **B. 풀 패키지 (선택)** | **방안 A 전체 + 탭 그룹/컬러 태그 + 읽기 목록(`rust://reading-list`)** | `tabs.rs`, `session.rs`, `chrome_ui`, `i18n_table.rs` 변경 범위가 크고 단위/통합 검증이 더 필요하지만, 사용자가 원한 "전반적 UI 개선 + 크롬 주요 기능"을 한 번에 완성도 있게 달성. |
| **C. 전면 리디자인 + 최소 기능** | Arc/Dia풍 플로팅 레이아웃으로 대개편 + 전체화면/URL 복사만 추가 | 시각적 변화는 가장 크나 Blitz의 `backdrop-filter` 미지원으로 유리 효과에 한계가 있고, 크롬 기능 추가가 부족함. |

사용자는 **방안 B(풀 패키지)**를 선택했다.

## 5. 상세 설계

### 5.1 동적 모던 UI 업그레이드 (`src/chrome_ui/*`, `src/app/mod.rs`, `src/app/input.rs`, `src/app/popup.rs`)

기존 `Neutral Paper & Obsidian` + 코발트 토큰을 유지·정교화하며 다음을 개선한다.

1. **토큰 및 깊이(Depth) 체계 보강 (`src/chrome_ui/mod.rs`)**
   - `THEME_CSS`에 미세 표면 대비(`--surface-elevated`), 일관된 코너 라디우스 토큰(`--r-sm`, `--r-md`, `--r-lg`), 시크릿 전용 테마 오버라이드(`html.incognito`) 변수를 추가한다.
   - 다크/라이트 모드 모두 카드·팝업·활성 탭의 상단 specular 하이라이트와 그림자 대비를 정리해 플랫하지만 입체감 있는 현대적 마감을 만든다.
2. **일회성 모션 및 마이크로 인터랙션 (`THEME_CSS` + `enter_attrs`)**
   - `rb-stagger` 유틸리티: 홈(새 탭) Bento 카드·빠른 실행 타일, 북마크/방문 기록/읽기 목록 행, 명령 팔레트/다운로드 리스트의 **초기 진입 시에만** 짧은 `animation-delay`(행당 18~24ms, 최대 160ms 캡)로 부드럽게 올라오는 스태거 애니메이션 적용(상태 갱신 시 `enter_attrs`의 음수 delay 규칙으로 재시작 방지).
   - **상태 토스트 슬라이드 인**: `status_note`가 바뀔 때 `rb-slide-l` 일회성 진입 + 완료/경고 색상 도트 표시.
   - **주소창(Omnibox) 개선**:
     - 포커스 시 미세한 확장감·코발트 링 전환(`box-shadow`, `border-color`) 및 내부 **URL 복사 버튼**(클릭 시 `copy-url` 액션 → 클립보드 복사 + 잠시 체크 아이콘으로 바뀌는 피드백).
     - 로딩 완료 시 2px 진행 바 완료 스윕 유지 + 로드 실패 시 잠시 붉은 톤 엣지 피드백.
   - **탭 바**: 그룹 컬러 인디케이터/접기 배지, 음소거/LIVE 스피커 아이콘 버튼, 호버 시 부드러운 닫기 버튼 페이드인 및 활성 탭 상단 하이라이트.
   - **팝업 · 명령 팔레트 · 설정**: 섹션 간 간격·라벨 웨이트 정리, 버튼 호버 리프트(`translateY(-1px)`)와 클릭 스케일(`0.96`), 필터 칩 활성 상태 대비 강화, 빈 상태 일러스트(기존 SVG 아이콘 기반) 정돈.
   - **내장 페이지(홈 · 북마크 · 방문 기록 · 읽기 목록)**: 검색창 포커스 전환, 카드 호버 리프트, 요약 수치 카운트 강조(`tabular-nums`), 상단 내비게이션 탭(북마크 / 방문 기록 / 읽기 목록 간 원클릭 전환 바)으로 일관된 Chrome 스타일 관리 페이지 경험 제공.
   - 모든 모션은 `@media (prefers-reduced-motion: reduce)`를 존중한다.

### 5.2 시크릿 창 (`--incognito`, `Cmd+Shift+N` / `Ctrl+Shift+N`)

기존 프로세스당 1창 구조(`LaunchOptions`)를 그대로 활용해 격리를 단순하고 완벽하게 보장한다.

- **실행 경로**:
  - `src/app/launch.rs`: `LaunchOptions.incognito: bool` (`--incognito` CLI 플래그) 추가 및 `to_args()` 직렬화.
  - `src/app/input.rs`: `Cmd+Shift+N`(macOS) / `Ctrl+Shift+N`(Windows/Linux) → `open_new_incognito_window()`.
  - `src/app/navigation.rs`: `macos_shortcut_key(45, true)`가 `KeyCode::KeyN`을 전달(기존 `KeyCode::KeyN`과 동일, `shift` 구분은 `ctrl_shortcut`에서 처리).
  - 설정 팝업 및 명령 팔레트(`새 시크릿 창 열기`)에도 추가.
- **격리 규칙 (`self.incognito == true`)**:
  - `wry` WebView: `WebViewBuilder::with_incognito(true)` (macOS는 이미 `WKWebsiteDataStore::nonPersistentDataStore` 사용 확인됨; Windows WebView2는 `vendor/wry/src/webview2/mod.rs` 지원 여부를 구현 시 확인하고, 미지원 시 임시 프로필 폴더(`WebContext::new`)를 사용해 창 종료 시 삭제한다).
  - HTTP 쿠키: `src/net.rs`에서 디스크 쿠키 파일을 읽거나 저장하지 않고 메모리 전용 쿠키 저장소 사용.
  - **쓰기 차단**: `history.record()`, `session::save()`, `page_cache` 디스크 쓰기, `favicon` 디스크 쓰기, `prefs.js_hosts`/`palette_recent` 저장, `downloads` 영속 저장을 모두 건너뛴다.
  - 새 시크릿 창에서 `Cmd+N`을 누르면 일반 창을 열고, `Cmd+Shift+N`은 시크릿 창을 연다.
- **시각 표시**:
  - `html.incognito` 클래스 + 깊은 슬레이트/퍼플-그레이 프레임 토큰 + 주소창 우측 또는 타이틀바 우측의 컴팩트 `시크릿` 배지(아이콘 포함).
  - 새 탭(`rust://home`)도 시크릿 안내 헤더(기록/쿠키 미저장 요약)로 전환 표시.

### 5.3 인터넷 사용 기록 삭제 (`Cmd+Shift+Delete` / `Ctrl+Shift+Delete`)

- **진입점**: 단축키(`Cmd+Shift+Backspace`/`Delete` on macOS, `Ctrl+Shift+Delete` elsewhere), 설정 팝업 `개인정보 및 데이터` 섹션, 명령 팔레트(`인터넷 사용 기록 삭제…`).
- **UI**: 새 `PopupKind::ClearData` 모달(중앙 정렬 소형 팝업, `enter_attrs` 드롭 인):
  - 체크박스 항목 4개(기본: 방문 기록 + 캐시 ON, 쿠키/다운로드 목록 OFF — 사용자가 실수로 로그인 날리지 않도록 안전한 기본값):
    1. **방문 기록** (`history.clear()` + 디스크 저장)
    2. **캐시된 페이지 및 아이콘** (`HtmlCache` 비우기 + `page_cache` 디렉터리 정리 + `favicon` 캐시 정리)
    3. **쿠키 및 로그인 정보** (메모리 쿠키 jar 초기화 + 디스크 쿠키 파일 삭제 + 열려 있는 JS WebView의 `clear_all_browsing_data()` 가능한 경우 호출; 플랫폼 한계 시 상태 토스트로 재시작 안내)
    4. **다운로드 목록** (UI 목록만 비움, 실제 내려받은 파일은 절대 삭제하지 않음)
  - `취소` / `삭제` 버튼(빨간 danger 강조, `Escape` 닫기). 삭제 완료 후 토스트 알림 및 열려 있는 `rust://history`/`rust://home` 리빌드.

### 5.4 탭 음소거 (Mute Tab)

- **상태**: `Tab.muted: bool` (기본 `false`). `session.json`에 `#[serde(default)]`로 저장하지 않음(새 세션은 기본 소리 켜짐).
- **JS 모드 구현 (`src/app/navigation.rs`)**:
  - `MEDIA_SCRIPT`에 `window.__rbSetMuted(on)` 함수를 추가해 현재 및 이후 추가되는 모든 `<video>`/`<audio>` 요소의 `muted` 상태를 제어(`MutationObserver` 또는 주기 체크 + `play` 이벤트 리스너).
  - 페이지 전환/로드 완료 후 `tab.muted == true`면 `evaluate_script("window.__rbSetMuted && window.__rbSetMuted(true)")`를 재적용해 탭 단위 음소거를 유지.
  - `audible()` 판정과 `media_active` 보고는 `tab.muted`가 켜져도 미디어 재생 여부를 알 수 있게 원본 오디오 활성(`muted`는 브라우저가 강제한 플래그 `e.dataset.rbForcedMute`로 구분)을 유지한다. 그래야 음소거 후에도 스피커(음소거됨) 아이콘을 다시 눌러 해제할 수 있다.
- **UI**:
  - 탭의 `LIVE` 배지 옆(또는 통합)에 클릭 가능한 스피커/음소거 아이콘(`data-action="toggle-mute:{idx}"`) 표시. `media_active || muted`일 때 노출(핀 탭은 작은 점/오버레이로 표시하지 않고 우클릭 메뉴로 제어).
  - 탭 우클릭 메뉴에 `사이트 소리 끄기` / `사이트 소리 켜기` 항목 추가.
  - 명령 팔레트에도 `현재 탭 음소거 전환` 추가.
- **Clean 모드**: 오디오 엔진이 없으므로 우클릭 메뉴에서는 상태 토스트 또는 비활성 표시(단순하게 JS 탭이거나 이미 `muted`일 때 활성화).

### 5.5 전체화면 토글

- **단축키**: macOS `Cmd+Ctrl+F`, Windows/Linux `F11`. (`macos_shortcut_key`에 `Ctrl` 조합 예외 처리 필요 — `wry_web_view.rs`는 `cmd && !ctrl && !alt`만 가로채므로 macOS에서 `Cmd+Ctrl+F`는 메뉴/윈도우 핸들러 경로 확인이 필요. **구현 시 `vendor/wry`의 `performKeyEquivalent:` 조건을 깨지 않고 동작하도록 `F11`과 `Cmd+Ctrl+F` 모두 단위/수동 검증**, 필요 시 `macos_fullscreen_shortcut` 처리 추가.)
- **동작**:
  - `BrowserApp.user_fullscreen: bool` 추가(기존 WebView 영상 전체화면 `set_fullscreen`과 충돌하지 않도록 구분).
  - 토글 시 `win.set_fullscreen(on.then_some(Fullscreen::Borderless(None)))` 호출.
  - 전체화면 중에는 **상단 크롬 높이를 숨기거나 유지?** → **내 호출**: 단순하고 예측 가능한 **상단 크롬 유지(macOS/Windows 기본 풀스크린 유사)**로 시작하고, 필요 시 추후 자동 숨김 옵션을 추가한다.
  - `⚙ 설정` 팝업과 명령 팔레트에 `전체화면` 항목 추가.

### 5.6 탭 그룹 / 컬러 태그

- **데이터 모델 (`src/tabs.rs`, `src/session.rs`)**:
  - `TabGroupColor`: 6색 (`Blue`, `Green`, `Amber`, `Red`, `Purple`, `Slate`) — 라이트/다크 모드 각각 고대비 CSS 변수 매핑.
  - `TabGroup`: `{ id: u64, name: String, color: TabGroupColor, collapsed: bool }`.
  - `Tab.group_id: Option<u64>`.
  - `BrowserApp.tab_groups: Vec<TabGroup>`, `next_group_id: u64`.
  - `SavedWindow`에 `#[serde(default)] pub tab_groups: Vec<SavedTabGroup>`, `SavedTab`에 `#[serde(default)] pub group_id: Option<u64>` 추가(기존 `session.json` 하위 호환 100%).
- **규칙 / 불변식**:
  - 그룹에 속한 탭이 0개가 되면 빈 그룹은 자동 제거.
  - 핀 탭은 그룹에 속할 수 없음(그룹 지정 시 자동 해제하거나 핀 탭 메뉴에서 숨김).
  - 같은 그룹의 탭들은 탭 바에서 **연속 배치**되도록 이동(`ensure_group_contiguous` 헬퍼 + 단위 테스트).
  - `collapsed == true`인 그룹의 탭들은 **활성 탭이 그 그룹에 없는 한** 탭 바에서 숨기고 그룹 칩에 탭 수 배지(`2` 등)를 표시. 활성 탭을 그룹 안으로 이동하거나 그룹 탭으로 전환하면 자동으로 펼친다.
- **UI**:
  - 탭 바에서 그룹의 첫 탭 앞에 클릭 가능한 컬러 필 칩(`.tab-grp`, 이름 또는 작은 컬러 도트 + 접힌 경우 개수 배지) 렌더링.
    - 좌클릭: 접기/펼치기 토글.
    - 우클릭: `PopupKind::TabGroupMenu` — 이름/색상 편집(`PopupKind::TabGroupEditor`), 그룹에 새 탭 추가, 그룹 해제, 그룹 닫기.
  - 그룹에 속한 탭들 하단 또는 상단에 2px 컬러 언더라인/액센트 표시.
  - 탭 우클릭 메뉴: `새 그룹에 탭 추가`, (기존 그룹 있으면) `그룹으로 이동`, (이미 그룹이면) `그룹에서 제거`.
  - 탭 드래그 재정렬 시 기존 드래그 로직과 충돌하지 않게 그룹 멤버 이동 시 `group_id`를 보존하고 필요 시 인접 규칙을 유지한다.

### 5.7 읽기 목록 (`rust://reading-list`)

- **저장소 (`src/reading_list.rs`, 신규 모듈)**:
  - `<app_data_dir>/reading_list.json` (`atomic_write_private` 사용, 시크릿 창에서는 쓰기 차단).
  - 항목: `{ url: String, title: String, added_at: u64, read: bool }`.
  - URL 중복 추가 시 `read = false`로 갱신하거나 기존 항목 안내(제목 갱신).
  - 단위 테스트: 추가·중복 처리·읽음 토글·삭제·저장/재로드·손상 파일 방어.
- **진입점**:
  - 주소창 우측(별표 북마크 옆) 또는 페이지 우클릭 메뉴/명령 팔레트/설정 팝업에서 `읽기 목록에 추가` / `읽기 목록 열기`. (상단 크롬 단순화 원칙상 툴바 바깥에는 새 아이콘을 추가하지 않고 우클릭 메뉴·설정·팔레트·내장 페이지 내비 탭에서 접근.)
  - `rust://reading-list` 내부 페이지:
    - 북마크/방문 기록과 동일한 상단 내비 바(`북마크` / `방문 기록` / `읽기 목록`)와 검색창.
    - 필터 칩: `읽지 않음` / `읽음` / `전체`.
    - 각 항목: 파비콘/모노그램, 제목, 도메인, 추가 시각, **읽기 모드로 열기** 버튼, **읽음 표시 / 되돌리기** 버튼, **삭제** 버튼.
    - 상단 `현재 페이지 추가` 버튼(활성 웹 탭이 `http(s)`일 때).
    - 빈 상태 안내 카드.

## 6. 빌더에게 맡기는 세부 결정

- 각 SVG 아이콘(스피커, 음소거, 시크릿, 휴지통, 북마크 플러스/리딩리스트, 전체화면, URL 복사, 체크)의 정확한 패스 데이터.
- `src/chrome_ui/`의 구체적인 여백(px), 그림자 알파값, 컬러 6종의 라이트/다크 헥스 코드 미세 조정.
- `PopupKind::ClearData`, `PopupKind::TabGroupMenu`, `PopupKind::TabGroupEditor`의 정확한 높이 추정식(기존 `estimate_popup_height` 패턴 준수).
- 구현 중 발견하는 `vendor/wry`의 Windows WebView2 `with_incognito` / `clear_all_browsing_data` 지원 여부에 따른 최소한의 조건부 컴파일 분기.
- `src/i18n_table.rs`의 영문/중문/일문 번역 문구.

## 7. 검증 계획

1. **단위 테스트**:
   - `tabs.rs`: 그룹 연속 배치, 빈 그룹 자동 삭제, 핀 탭 보호, 접힘/펼침 규칙
   - `session.rs`: `tab_groups`·`group_id` 저장/복원 및 구버전 JSON 하위 호환
   - `reading_list.rs`: 추가·중복·읽음 토글·삭제·직렬화/역직렬화
   - `app::launch`: `--incognito` 인자 파싱·왕복
   - `app::navigation`: `macos_shortcut_key`, `MEDIA_SCRIPT` 음소거 IPC 파싱
   - `chrome_ui`: 새 팝업/페이지(`reading-list`, `clear-data`, `incognito` 홈)가 Blitz에서 정상 파싱·레이아웃·애니메이션 해석되는지
   - `i18n`: `every_key_is_translated` 통과
2. **정적 검증**: `cargo test` 전체 통과, `cargo clippy --no-deps -- -D warnings` 통과, `rustfmt --edition 2024`.
3. **로컬 빌드/실행 검증**: `RCB_BOOKMARK_SYNC_URL`을 포함해 `scripts/macos-bundle.sh` 빌드 후 `/Applications/Rust Clean Browser.app`에 재설치 및 실행 확인.
