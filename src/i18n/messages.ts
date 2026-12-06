export type Locale = "en" | "ko";

type Msg = string | ((args: Record<string, string | number>) => string);

export const MESSAGES: Record<Locale, Record<string, Msg>> = {
  en: {
    // App chrome
    "app.title": "Dripper",
    "titlebar.toggleSidebar": "Toggle Sidebar (⌘B)",
    "sidebar.tab.explorer": "Explorer",
    "sidebar.tab.studio": "Studio",
    "sidebar.tab.studio.tooltip": "Studio — PROJECT.md + relation graph",
    "sidebar.tab.work": "Work",
    "sidebar.tab.work.tooltip": "Work Hub",
    "sidebar.openFolder": "Open Folder",
    "sidebar.noFolder": "No folder opened",
    "sidebar.lang.label": "Language",
    "sidebar.lang.en": "EN",
    "sidebar.lang.ko": "KO",

    // Studio header / actions
    "studio.title": "Studio — {agent} Context",
    "studio.live": "{n} live session",
    "studio.idle": "idle",
    "studio.counts": "Nodes {nodes} · Edges {edges}",
    "studio.active": " · ● {n} active",
    "studio.openFolderFirst": "Open a folder first",
    "studio.editSpec": "Edit PROJECT.md",
    "studio.createSpec": "+ PROJECT.md",
    "studio.editSpecTip": "Open PROJECT.md editor",
    "studio.createSpecTip": "Create PROJECT.md and open editor",
    "studio.runBootstrap": "▶ Run /bootstrap",
    "studio.runArchitect": "▶ Run Architect",
    "studio.running": "Running…",
    "studio.runBootstrapTip":
      "Seed architect + run /bootstrap in the claude terminal",
    "studio.runArchitectTip":
      "Seed .cursor/rules/architect.mdc + send architect prompt to the cursor terminal",
    "studio.runSpecFirst": "Create PROJECT.md first",
    "studio.runSaveFirst": "Save PROJECT.md first",
    "studio.refresh": "Refresh",
    "studio.activeTitle": "Currently used resources",
    "studio.resetLayout": "Reset layout",

    // Studio bootstrap confirms
    "studio.confirm.claude":
      "This will scaffold from PROJECT.md and auto-run /bootstrap in the right-side claude terminal.\n\nExisting files with the same names will not be overwritten. Continue?",
    "studio.confirm.cursor":
      "This will scaffold .cursor/rules/architect.mdc from PROJECT.md and auto-send an architect prompt to the right-side cursor terminal.\n\nExisting files with the same names will not be overwritten. Continue?",
    "studio.confirm.unsavedSpec":
      "PROJECT.md has unsaved changes. Close without saving?",

    // Side panel
    "studio.side.bootstrap": "Bootstrap result",
    "studio.side.detail": "Detail",
    "studio.side.close": "Close",
    "studio.side.dragHint": "Drag to move",
    "studio.detail.openFile": "Open file",
    "studio.detail.callsTitle": "Calls →",
    "studio.detail.calledByTitle": "← Used by",
    "studio.detail.callsEmpty": "No outgoing [[link]] in this resource",
    "studio.detail.calledByEmpty": "Nothing [[links]] to this resource",
    "studio.detail.hint": "Click a chip to move the graph selection to that node.",

    // Bootstrap result
    "bootstrap.created": "Created",
    "bootstrap.noNew": "No new files — already exist",
    "bootstrap.skipped": "Skipped",
    "bootstrap.runningTitle": "Running",
    "bootstrap.runningClaude":
      "/bootstrap was auto-sent to the right-side claude terminal. The architect agent will now read PROJECT.md and generate scaffolding.",
    "bootstrap.runningCursor":
      "An architect prompt was auto-sent to the right-side cursor terminal. cursor-agent will read PROJECT.md and scaffold .cursor/rules and AGENTS.md.",

    // Spec modal
    "spec.title": "PROJECT.md",
    "spec.save": "● Save",
    "spec.saving": "Saving…",
    "spec.saved": "Saved",
    "spec.saveTip": "Save (⌘S)",
    "spec.noChanges": "No changes",
    "spec.close": "Close",
    "spec.openFolderFirst": "Open a folder first.",
    "spec.initializing": "Initializing…",
    "spec.placeholder": "Describe what you want to build…",

    // Relation graph
    "rg.empty.title": "No resources to draw yet.",
    "rg.empty.body":
      "Write PROJECT.md, press Bootstrap, then run /bootstrap in the claude terminal and the architect will scaffold things.",
    "rg.scanning": "Scanning…",
    "rg.waiting": "Waiting for scan result",

    // Harness copy (tooltips)
    "harness.tooltip.global":
      "This is the config inside ~/.claude (or ~/.cursor) — shared across all projects.",
    "harness.tooltip.project":
      "The .claude (or .cursor) folder in the currently opened project — rules, skills, and agents used only here.",
    "harness.tooltip.session":
      "Shows in real time which skills, agents, and commands the running session is invoking.",
    "harness.help.skill":
      "SKILL.md's name and description tell the LLM when to use this skill. Make the description one clear line.",
    "harness.help.agent":
      'LLM for sub-tasks. In description, write 1–2 sentences on "when to call". Use the tools field to restrict available tools.',
    "harness.help.command":
      "A shortcut command called as /<name>. Since the user invokes it explicitly, keep it short and clear.",
    "harness.help.claudemd":
      'A guide always loaded at project entry. Summarize code style, dos and don\'ts, test commands — the "this is how we do it here" rules.',
    "harness.help.agentsmd":
      "Cursor's AGENTS.md — bundles project rules together with how to use agents.",
    "harness.wizard.kebabHint":
      "Lowercase letters, digits, hyphens only (e.g. my-skill). Must start with a letter.",
    "harness.wizard.descriptionHint":
      "Describe in one line when the LLM should use this.",
    "harness.wizard.projectDisabled":
      "Project scope requires opening a folder first.",
    "harness.wizard.collision":
      "A file with the same path already exists. Use a different name or edit it directly in Monaco.",
    "harness.live.live": "in use now",
    "harness.live.recent": ({ mins }) => `used ${mins}m ago`,
    "harness.stale": "no recent activity — waiting",

    // WorkPanel / Relation view
    "work.relation.empty":
      "In the Agenda tab, select an item from the JIRA box and press Similarity.",
    "work.resetConfirm":
      "This will erase all synced data (connections and credentials are kept).\n\nContinue?",
    "work.files.hint1":
      "Reads local files directly. Supports OneDrive sync folders ",
    "work.files.hint2":
      " as well as any combination of arbitrary local folders. No auth or cloud setup needed.",
    "work.resource.empty": "No items registered yet.",
    "work.relation.clear": "← Clear",
    "work.relation.relatedTo": "Related to {n} {label}",
    "work.relation.item": "item",
    "work.relation.items": "items",
    "work.relation.selectedHeading": "Selected",
    "work.relation.relatedHeading": "Related ({n})",
    "work.relation.noneFound": "No related items found.",
    "work.relation.collapse": "Collapse",
    "work.relation.expand": "Show details",
    "work.relation.open": "Open",
    "work.title": "Work Hub",
    "work.syncRange": "Sync range",
    "work.sync": "Sync",
    "work.syncAllTip": "Sync every source with the range above",
    "work.reset": "Reset data",
    "work.resetTip":
      "Delete all synced items, relations, vectors, and clusters (keeps connections)",
    "work.resetComplete":
      "Reset complete — removed {items} items, {relations} relations, {vectors} vectors, {clusters} clusters.",
    "work.connections": "Connections",
    "work.connectionSetup": "Connection Setup",
    "work.notConfigured": "Not configured",
    "work.noFolderPicked": "No folder picked",
    "work.noFoldersSelected": "No folders selected. Use \"Pick folders\".",
    "work.folderOne": "Folder: {p}",
    "work.foldersMany": "{n} folders: {first}{more}",
    "work.allAccessible": "All accessible {plural}",
    "work.filtering": "Filtering {n} {plural}: {keys}{more}",
    "work.syncing": "Syncing…",
    "work.syncingProgress": "Syncing · {current} / {total}",
    "work.tokenSaved": "saved",
    "work.tokenMissing": "missing",
    "work.tokenLine": "{label} / token {state}",
    "work.syncThis": "Sync this source using the range \"{range}\"",
    "work.choose": "Choose which {plural} to sync",
    "work.close": "Close",
    "work.pickFolders": "Pick folders",
    "work.pickFoldersTip": "Add folders to selection",
    "work.disconnect": "Disconnect",
    "work.displayName": "Display name",
    "work.baseUrl": "Base URL, e.g. https://company.atlassian.net",
    "work.atlassianEmail": "Atlassian account email (Cloud)",
    "work.apiToken": "API token / personal access token",
    "work.hideToken": "Hide token",
    "work.showToken": "Show token",
    "work.saveConnection": "Save Connection",
    "work.openOneDriveApp": "Open OneDrive app",
    "work.removeFolder": "Remove this folder",
    "inventory.searchPlaceholder": "Search (name, description)",

    // Template descriptions
    "tpl.skill.blank.desc": "Only fill in name and description; write the body yourself.",
    "tpl.skill.blank.body": "Write the body here.\n",
    "tpl.skill.howto.desc": "Checklist + flow scaffolding.",
    "tpl.skill.howto.body": ({ name }) =>
      `# ${name}\n\n## When to use\n- ...\n\n## Steps\n1. ...\n2. ...\n3. ...\n\n## Notes\n- ...\n`,
    "tpl.agent.reviewer.desc": "Starting point for a code/doc review agent.",
    "tpl.agent.reviewer.body": ({ name, description }) =>
      `# ${name}\n\n${description}\n\n## Review checklist\n- Do the changes match the task intent?\n- Any spec violations?\n- Where could regressions appear?\n\nOutput as a "FINDING / SEVERITY / SUGGESTION" table.\n`,
    "tpl.claudemd.desc":
      "Project entry guide scaffolding (Stack / Run / Conventions / Pointers).",
    "tpl.command.blank.desc": "Write the shortcut body yourself.",
    "tpl.command.blank.body": ({ name }) =>
      `# /${name}\n\nDescribe in one paragraph what this command does.\n`,
    "tpl.rule.blank.desc":
      "Empty rule with frontmatter only. Adjust globs/alwaysApply yourself.",
    "tpl.rule.blank.body": ({ name }) =>
      `# ${name}\n\nWrite the rule body here.\n`,
    "tpl.rule.scoped.desc": "Rule scaffolding that applies only on specific path patterns.",
    "tpl.rule.scoped.body": ({ name }) =>
      `# ${name}\n\n## Applies to\n- Set path patterns in the globs frontmatter (e.g. src/**/*.ts).\n\n## Rules\n- ...\n- ...\n`,

    // New Resource Wizard
    "wizard.title": "New — {agent}",
    "wizard.close": "Close",
    "wizard.step1.heading": "What do you want to create?",
    "wizard.step2.heading": "Where should it live?",
    "wizard.step3.heading.name": "Name and description",
    "wizard.step3.heading.body": "Body guide",
    "wizard.step3.hint.claude":
      "Pick a CLAUDE.md body scaffold in the next step.",
    "wizard.step3.hint.cursor":
      "Pick an AGENTS.md body scaffold in the next step.",
    "wizard.step3.placeholder.ruleDesc": "Scope/intent this rule covers",
    "wizard.step3.placeholder.skillDesc": "Use when ...",
    "wizard.step4.heading": "Pick a template",
    "wizard.scope.global": "Global",
    "wizard.scope.global.sub": "~/.{agent} — shared across all projects",
    "wizard.scope.project": "Project",
    "wizard.agentsProjectOnly": "AGENTS.md is project-only.",
    "wizard.cancel": "Cancel",
    "wizard.prev": "Back",
    "wizard.next": "Next",
    "wizard.create": "Create",
    "wizard.creating": "Creating…",
    "wizard.kind.skill": "Skill",
    "wizard.kind.skill.claude.desc": "Reusable domain capability",
    "wizard.kind.skill.cursor.desc": "Reusable capability based on SKILL.md",
    "wizard.kind.agent": "Agent",
    "wizard.kind.agent.desc": "LLM dedicated to sub-tasks",
    "wizard.kind.command": "Command",
    "wizard.kind.command.desc": "/<name> shortcut command",
    "wizard.kind.claudemd": "CLAUDE.md",
    "wizard.kind.claudemd.desc": "Project entry guide",
    "wizard.kind.rule": "Rule",
    "wizard.kind.rule.desc": ".cursor/rules/*.mdc — code/context rules",
    "wizard.kind.agentsmd": "AGENTS.md",
    "wizard.kind.agentsmd.desc": "Project guide (Cursor entry doc)",
  },
  ko: {
    "app.title": "Dripper",
    "titlebar.toggleSidebar": "사이드바 토글 (⌘B)",
    "sidebar.tab.explorer": "탐색기",
    "sidebar.tab.studio": "스튜디오",
    "sidebar.tab.studio.tooltip": "스튜디오 — PROJECT.md + 관계 그래프",
    "sidebar.tab.work": "작업",
    "sidebar.tab.work.tooltip": "Work Hub",
    "sidebar.openFolder": "폴더 열기",
    "sidebar.noFolder": "열린 폴더 없음",
    "sidebar.lang.label": "언어",
    "sidebar.lang.en": "EN",
    "sidebar.lang.ko": "KO",

    "studio.title": "스튜디오 — {agent} 컨텍스트",
    "studio.live": "{n}개의 활성 세션",
    "studio.idle": "대기 중",
    "studio.counts": "노드 {nodes} · 엣지 {edges}",
    "studio.active": " · ● {n}개 사용 중",
    "studio.openFolderFirst": "폴더를 먼저 여세요",
    "studio.editSpec": "PROJECT.md 편집",
    "studio.createSpec": "+ PROJECT.md",
    "studio.editSpecTip": "PROJECT.md 편집기 열기",
    "studio.createSpecTip": "PROJECT.md를 만들고 편집기 열기",
    "studio.runBootstrap": "▶ /bootstrap 실행",
    "studio.runArchitect": "▶ Architect 실행",
    "studio.running": "실행 중…",
    "studio.runBootstrapTip":
      "architect 시드 + claude 터미널에서 /bootstrap 실행",
    "studio.runArchitectTip":
      ".cursor/rules/architect.mdc 시드 + cursor 터미널에 architect 프롬프트 전송",
    "studio.runSpecFirst": "PROJECT.md를 먼저 만드세요",
    "studio.runSaveFirst": "PROJECT.md를 먼저 저장하세요",
    "studio.refresh": "새로고침",
    "studio.activeTitle": "현재 사용 중인 자원",
    "studio.resetLayout": "레이아웃 초기화",

    "studio.confirm.claude":
      "PROJECT.md 기반으로 골격을 생성하고, 우측 claude 터미널에서 /bootstrap 을 자동 실행합니다.\n\n이미 같은 이름의 파일이 있으면 덮어쓰지 않습니다. 계속할까요?",
    "studio.confirm.cursor":
      "PROJECT.md 기반으로 .cursor/rules/architect.mdc 골격을 생성하고, 우측 cursor 터미널에 architect 프롬프트를 자동 전송합니다.\n\n이미 같은 이름의 파일이 있으면 덮어쓰지 않습니다. 계속할까요?",
    "studio.confirm.unsavedSpec":
      "PROJECT.md에 저장되지 않은 변경 사항이 있습니다. 저장하지 않고 닫을까요?",

    "studio.side.bootstrap": "Bootstrap 결과",
    "studio.side.detail": "상세",
    "studio.side.close": "닫기",
    "studio.side.dragHint": "드래그하여 이동",
    "studio.detail.openFile": "파일 열기",
    "studio.detail.callsTitle": "호출 →",
    "studio.detail.calledByTitle": "← 사용처",
    "studio.detail.callsEmpty": "이 자원의 본문에 [[link]]가 없습니다",
    "studio.detail.calledByEmpty": "이 자원을 [[link]]하는 곳이 없습니다",
    "studio.detail.hint":
      "칩을 클릭하면 그래프 선택이 해당 노드로 이동합니다.",

    "bootstrap.created": "생성됨",
    "bootstrap.noNew": "새로 생성된 파일 없음 — 이미 존재함",
    "bootstrap.skipped": "건너뜀",
    "bootstrap.runningTitle": "실행 중",
    "bootstrap.runningClaude":
      "/bootstrap 이 우측 claude 터미널로 자동 전송되었습니다. architect 에이전트가 PROJECT.md를 읽고 골격을 생성합니다.",
    "bootstrap.runningCursor":
      "architect 프롬프트가 우측 cursor 터미널로 자동 전송되었습니다. cursor-agent가 PROJECT.md를 읽고 .cursor/rules와 AGENTS.md를 만듭니다.",

    "spec.title": "PROJECT.md",
    "spec.save": "● 저장",
    "spec.saving": "저장 중…",
    "spec.saved": "저장됨",
    "spec.saveTip": "저장 (⌘S)",
    "spec.noChanges": "변경 사항 없음",
    "spec.close": "닫기",
    "spec.openFolderFirst": "먼저 폴더를 여세요.",
    "spec.initializing": "초기화 중…",
    "spec.placeholder": "무엇을 만들고 싶은지 적어주세요…",

    "rg.empty.title": "아직 그릴 자원이 없습니다.",
    "rg.empty.body":
      "PROJECT.md를 적고 Bootstrap을 누른 뒤, claude 터미널에서 /bootstrap을 실행하면 architect가 골격을 만듭니다.",
    "rg.scanning": "스캔 중…",
    "rg.waiting": "스캔 결과 대기 중",

    "harness.tooltip.global":
      "이건 ~/.claude (또는 ~/.cursor) 안의 설정 — 모든 프로젝트에서 공유돼요.",
    "harness.tooltip.project":
      "지금 연 폴더의 .claude (또는 .cursor) — 이 프로젝트에서만 쓰는 규칙·스킬·에이전트.",
    "harness.tooltip.session":
      "지금 돌고 있는 세션이 어떤 스킬·에이전트·커맨드를 부르고 있는지 실시간으로 보여줘요.",
    "harness.help.skill":
      "SKILL.md 의 name·description 으로 LLM이 언제 이 스킬을 쓸지 결정합니다. description 한 줄을 또렷이.",
    "harness.help.agent":
      "서브태스크용 LLM. description 에 \"언제 호출할지\"를 1~2문장으로 쓰세요. tools 필드로 사용 가능 도구를 제한할 수 있어요.",
    "harness.help.command":
      "/<name> 으로 직접 부르는 단축 명령. 사용자가 명시적으로 부르는 만큼 짧고 명확하게.",
    "harness.help.claudemd":
      "프로젝트 진입 시 항상 로드되는 가이드. 코드 스타일·금기사항·테스트 명령 같은 \"여기는 이렇게 한다\"를 정리하세요.",
    "harness.help.agentsmd":
      "Cursor 의 AGENTS.md — 프로젝트 규칙 + 에이전트 사용 안내를 함께.",
    "harness.wizard.kebabHint": "소문자, 숫자, 하이픈만 (예: my-skill). 글자로 시작.",
    "harness.wizard.descriptionHint": "LLM이 언제 이걸 쓸지 한 줄로 설명하세요.",
    "harness.wizard.projectDisabled":
      "Project 스코프는 먼저 폴더를 열어야 가능해요.",
    "harness.wizard.collision":
      "이미 같은 경로의 파일이 있어요. 다른 이름을 쓰거나 Monaco 에서 직접 편집하세요.",
    "harness.live.live": "지금 사용 중",
    "harness.live.recent": ({ mins }) => `${mins}분 전 사용`,
    "harness.stale": "최근 활동 없음 — 잠시 대기 중",

    "work.relation.empty":
      "Agenda 탭의 JIRA 박스에서 항목을 선택하고 Similarity 버튼을 누르세요.",
    "work.resetConfirm":
      "모든 동기화 데이터를 삭제합니다. (연결과 인증은 유지됩니다)\n\n계속하시겠습니까?",
    "work.files.hint1":
      "로컬 파일을 직접 읽어 수집합니다. OneDrive 동기화 폴더 ",
    "work.files.hint2":
      " 뿐 아니라 임의의 로컬 폴더를 여러 개 선택할 수 있습니다. 인증/클라우드 설정은 필요하지 않습니다.",
    "work.resource.empty": "아직 등록된 항목이 없어요.",
    "work.relation.clear": "← 초기화",
    "work.relation.relatedTo": "{n}개 항목과 관련",
    "work.relation.item": "건",
    "work.relation.items": "건",
    "work.relation.selectedHeading": "선택됨",
    "work.relation.relatedHeading": "관련 ({n})",
    "work.relation.noneFound": "관련 항목이 없습니다.",
    "work.relation.collapse": "접기",
    "work.relation.expand": "상세 보기",
    "work.relation.open": "열기",
    "work.title": "Work Hub",
    "work.syncRange": "동기화 범위",
    "work.sync": "동기화",
    "work.syncAllTip": "위 범위로 모든 소스를 동기화합니다",
    "work.reset": "데이터 초기화",
    "work.resetTip":
      "동기화된 항목, 관계, 벡터, 클러스터를 모두 삭제합니다 (연결은 유지)",
    "work.resetComplete":
      "초기화 완료 — 항목 {items}개, 관계 {relations}개, 벡터 {vectors}개, 클러스터 {clusters}개 삭제됨.",
    "work.connections": "연결",
    "work.connectionSetup": "연결 설정",
    "work.notConfigured": "설정되지 않음",
    "work.noFolderPicked": "선택된 폴더 없음",
    "work.noFoldersSelected": "선택된 폴더가 없습니다. \"폴더 선택\"을 누르세요.",
    "work.folderOne": "폴더: {p}",
    "work.foldersMany": "폴더 {n}개: {first}{more}",
    "work.allAccessible": "접근 가능한 모든 {plural}",
    "work.filtering": "{n}개 {plural} 필터링: {keys}{more}",
    "work.syncing": "동기화 중…",
    "work.syncingProgress": "동기화 중 · {current} / {total}",
    "work.tokenSaved": "저장됨",
    "work.tokenMissing": "없음",
    "work.tokenLine": "{label} / 토큰 {state}",
    "work.syncThis": "범위 \"{range}\"로 이 소스 동기화",
    "work.choose": "동기화할 {plural} 선택",
    "work.close": "닫기",
    "work.pickFolders": "폴더 선택",
    "work.pickFoldersTip": "선택에 폴더 추가",
    "work.disconnect": "연결 해제",
    "work.displayName": "표시 이름",
    "work.baseUrl": "Base URL (예: https://company.atlassian.net)",
    "work.atlassianEmail": "Atlassian 계정 이메일 (Cloud)",
    "work.apiToken": "API 토큰 / 개인 액세스 토큰",
    "work.hideToken": "토큰 숨기기",
    "work.showToken": "토큰 표시",
    "work.saveConnection": "연결 저장",
    "work.openOneDriveApp": "OneDrive 앱 열기",
    "work.removeFolder": "이 폴더 제거",
    "inventory.searchPlaceholder": "검색 (이름, 설명)",

    "tpl.skill.blank.desc": "이름·설명만 채우고 본문은 직접 작성.",
    "tpl.skill.blank.body": "본문을 여기에 작성하세요.\n",
    "tpl.skill.howto.desc": "체크리스트 + 흐름도 골격.",
    "tpl.skill.howto.body": ({ name }) =>
      `# ${name}\n\n## 언제 사용\n- ...\n\n## 절차\n1. ...\n2. ...\n3. ...\n\n## 주의\n- ...\n`,
    "tpl.agent.reviewer.desc": "코드/문서 리뷰 전담 에이전트 시작점.",
    "tpl.agent.reviewer.body": ({ name, description }) =>
      `# ${name}\n\n${description}\n\n## Review checklist\n- 변경 의도가 task 와 일치하는가?\n- 명세 위반 없는가?\n- 회귀 가능성 있는 부분은?\n\n출력은 "FINDING / SEVERITY / SUGGESTION" 표로.\n`,
    "tpl.claudemd.desc":
      "프로젝트 진입 가이드 골격 (Stack / Run / Conventions / Pointers).",
    "tpl.command.blank.desc": "단축 명령 본문 직접 작성.",
    "tpl.command.blank.body": ({ name }) =>
      `# /${name}\n\n이 명령이 하는 일을 한 문단으로 설명하세요.\n`,
    "tpl.rule.blank.desc": "frontmatter 만 채워진 빈 규칙. globs/alwaysApply 는 직접 조정.",
    "tpl.rule.blank.body": ({ name }) =>
      `# ${name}\n\n규칙 본문을 여기에 작성하세요.\n`,
    "tpl.rule.scoped.desc": "특정 경로 패턴에서만 적용되는 규칙 골격.",
    "tpl.rule.scoped.body": ({ name }) =>
      `# ${name}\n\n## 적용 대상\n- globs 프론트매터에 경로 패턴을 적어주세요 (예: src/**/*.ts).\n\n## 규칙\n- ...\n- ...\n`,

    "wizard.title": "새로 만들기 — {agent}",
    "wizard.close": "닫기",
    "wizard.step1.heading": "무엇을 만들까요?",
    "wizard.step2.heading": "어느 범위에 둘까요?",
    "wizard.step3.heading.name": "이름과 설명을 적어주세요",
    "wizard.step3.heading.body": "본문 안내",
    "wizard.step3.hint.claude":
      "CLAUDE.md 본문 골격을 다음 단계에서 고르세요.",
    "wizard.step3.hint.cursor":
      "AGENTS.md 본문 골격을 다음 단계에서 고르세요.",
    "wizard.step3.placeholder.ruleDesc": "이 규칙이 다루는 범위/의도",
    "wizard.step3.placeholder.skillDesc": "Use when ...",
    "wizard.step4.heading": "템플릿 고르기",
    "wizard.scope.global": "Global",
    "wizard.scope.global.sub": "~/.{agent} — 모든 프로젝트에서 공유",
    "wizard.scope.project": "Project",
    "wizard.agentsProjectOnly": "AGENTS.md 는 프로젝트 전용이에요.",
    "wizard.cancel": "취소",
    "wizard.prev": "이전",
    "wizard.next": "다음",
    "wizard.create": "생성",
    "wizard.creating": "생성 중…",
    "wizard.kind.skill": "Skill",
    "wizard.kind.skill.claude.desc": "재사용 가능한 도메인 능력",
    "wizard.kind.skill.cursor.desc": "SKILL.md 기반 재사용 능력",
    "wizard.kind.agent": "Agent",
    "wizard.kind.agent.desc": "서브태스크 전담 LLM",
    "wizard.kind.command": "Command",
    "wizard.kind.command.desc": "/<name> 단축 명령",
    "wizard.kind.claudemd": "CLAUDE.md",
    "wizard.kind.claudemd.desc": "프로젝트 진입 가이드",
    "wizard.kind.rule": "Rule",
    "wizard.kind.rule.desc": ".cursor/rules/*.mdc — 코드/문맥 규칙",
    "wizard.kind.agentsmd": "AGENTS.md",
    "wizard.kind.agentsmd.desc": "프로젝트 가이드 (Cursor 진입 문서)",
  },
};

export function format(
  template: Msg,
  args?: Record<string, string | number>
): string {
  if (typeof template === "function") return template(args ?? {});
  if (!args) return template;
  return template.replace(/\{(\w+)\}/g, (_, key) =>
    args[key] !== undefined ? String(args[key]) : `{${key}}`
  );
}
