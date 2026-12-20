# c9watch roadmap（2026-12）

<!-- 「## 里程碑」這一節：標題不要改。
     里程碑格式：- [ ] M<n> [階段 k] <標題> — 完成條件：<便宜、可重跑的檢查>
     完成改成 - [x]；卡住時在行尾加 ⏸ 和原因。縮排的行算上一項的補充。
     行的順序就是做的順序。M 的編號是固定的代號，不代表順序。 -->

> **狀態（2026-12-04）：** owner 已回答「預先決定」的 19 題。「授權範圍」和「硬停止」還是提案，owner 沒有逐條確認；拿不準就當作要問。里程碑的順序和階段，是規劃者照第 1 題和第 13 題的答案重排的，重排後沒有經過獨立審查。

- 目標：成為無論 harness 如何變化，大家都會想用來檢視、監督、追蹤 agent 所作所為的工具，對人方便、對 agent 也方便。
- 基準：寫這份檔時 `main` 在 `c52d253`，最新發布版是 v0.12.0，之後 main 上有 10 個 commit 還沒發布。「範圍」裡寫的現況都是這個時間點的；開工前先對 repo 核對一次。
- 審查：這份計畫經過 2 輪獨立審查。第 2 輪之後的修改沒有再審。工時都是估計，沒有量過。

## 怎麼用這份檔

給照這份檔工作的 agent。這些規則不在 repo 的其他地方，所以寫在這裡。

1. 照檔案順序，一次做一個里程碑。每個里程碑開自己的分支（`feature/…`、`fix/…`、`docs/…`）和一個 PR。
2. 不直接 push 到 main。不推 tag，不發 release。PR 要不要合併，照 owner 在該 session 的指示；沒有指示就不合併。
3. `git add` 只加明確的路徑，不用 `git add -A`。
4. 完成條件有兩層。第一層是里程碑那一行的指令：便宜、可重跑；指令出錯、檔案不存在、輸出是空的或 null 時也不通過。它是必要條件，不是充分條件。第二層是縮排的「驗收內容」：由沒有寫這段程式的審查者逐項核對，全部成立才能打勾。只過第一層不算完成。
5. 完成條件從 repo 根目錄跑，只用唯讀指令（`git show`、`git grep`、`git cat-file`、`gh`、`codesign -d`），讀的是 `origin/main`。先跑 `git fetch -q origin main`。要驗還沒合併的 commit，把指令裡的 `origin/main` 換成那個 SHA 或 `HEAD`。PR 合進 main、兩層都過了才打勾。回傳非 0 可能是還沒做，也可能是環境問題（沒網路、沒有 `gh` 或 `jq`），看輸出分辨。
6. 不要執行 app 版的 `c9watch` 來試新的子指令：它遇到不認得的第一個參數會開 app，不會報錯（寫這份檔時實測）。完成條件一律不執行 app。
7. 自己做的、可以退回的選擇，記在 `docs/roadmap-2026-12-decisions.md`（放進同一個 PR），然後繼續做。
8. 碰到「硬停止」：停下來問 owner，在該里程碑行尾加 ⏸ 和原因，先做下一個不受影響的里程碑。
9. 桌面 app 只有 macOS 版。下面這些要 Mac 或 owner 才做得完；在沒有 macOS 的環境，做完能做的部分（core、CLI、測試、型別檢查），在 PR 說明寫清楚還缺哪些驗收，不要打勾：
    - M6 整項（簽章、已安裝的 app、#154 的手動驗證）。
    - M5 的 homebrew tap 和 `brew` 驗收；M15 的發版。
    - M3 檢查的後半（要 workflow 合進 main 並跑過一次排程）。
    - M2、M8、M9、M11、M12、M13、M14 的畫面驗收。
10. 驗收點：每個階段做完回來一次，給 owner 一頁報告（做了什麼、兩層驗收的結果、還缺什麼）。owner 說「發」才發版。
11. 這份檔現在只在分支 `docs/roadmap-2026-12`。從 main 開的分支看不到它；要不要先用 PR 把它合進 main，由 owner 決定。

## 里程碑

- [ ] M1 [階段 1] 文件和 CLI 說明跟上現況 — 完成條件：`c=$(git show origin/main:website/src/content/docs/compatibility.md) && h=$(git show origin/main:src-tauri/core/src/cli/mod.rs) && test -n "$h" && grep -q 'Applies to v0\.13' <<<"$c" && { grep -q 'Claude Code sessions' <<<"$h"; test $? -eq 1; }`
    - 範圍：相容性頁寫的是 v0.11.1；`--help` 還寫「Claude Code sessions」；how-it-works 只講 Claude Code；`docs/cli.md` 有 2 處寫 `NeedsPermission`；CLI skill 的狀態值和 `docs/cli.md` 不一致，也沒有說明 OpenCode 的支援程度。
    - 驗收內容：相容性頁的版本和 provider 清單符合下一版（v0.13）；how-it-works 講 5 個 provider；`--help` 每一行都不再只寫 Claude Code；skill 和 `docs/cli.md` 的狀態值一致；skill 說明 OpenCode 的支援程度。
    - 給 owner 看：網站相容性頁、`c9watch --help`。agent 工時 3–4 h。
- [ ] M3 [階段 1] 回歸語料和每日改版檢查 — 完成條件：`(for p in claude-code codex cursor pi opencode; do git cat-file -e origin/main:src-tauri/core/tests/corpus/$p/manifest.json || exit 1; done) && r=$(gh run list -R minchenlee/c9watch --workflow harness-drift.yml --branch main --event schedule --limit 1 --json conclusion --jq '.[0].conclusion') && test "$r" = success`
    - 範圍：每個 provider 至少 1 份有版本標記、去掉私人內容的真實紀錄，加上預期狀態（`manifest.json` 記 harness 版本和預期結果）。現在只有 Claude Code 有檔案樣本（`tests/fixtures/cc_*` 22 個檔：畫面樣本 13、紀錄檔 4、其他 5）。每日檢查的深度照第 4 題的決定：比對版本號，加上用語料重跑測試；不在 CI 裝 harness，不放金鑰。
    - 驗收內容：每份語料有一個測試真的重播它並比對預期狀態；每日檢查比對各 harness 的最新版和「最後驗證版」，落後寫在 CI 摘要（M2 做完後也寫進 `doctor`）。落後時 workflow 仍是 success；紅燈只代表檢查本身壞了。審查者記下那次 run 的 ID 和 commit，核對它是 main 的最新 commit，而且摘要裡有版本落後表。
    - 注意：這條檢查的後半要等 workflow 合進 main 並跑過一次排程（最多等一天），而且要有 `gh`。語料要用真實紀錄去識別化後製作；手上沒有某個 harness 的真實紀錄時，停下來問 owner，不要自己編一份當真實語料。
    - 給 owner 看：CI 摘要裡的「哪個 harness 落後幾版」表。agent 工時 10–14 h。
- [ ] M13 [階段 1] 活動時間軸 — 完成條件：`j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/activity-codex.json) && jq -e '.schema == 1 and (.events | length) >= 3 and any(.events[]; .kind == "command") and any(.events[]; .kind == "fileEdit")' <<<"$j" >/dev/null && git cat-file -e origin/main:src-tauri/core/tests/fixtures/cli-golden/activity-claude-code.json`
    - 範圍，照第 8 題的決定（做深，先做 Claude Code 和 Codex）。每個 session：改了哪些檔、跑了哪些指令、開了哪些 subagent、等了使用者多久、花多少，照時間排。今天只有「離開期間的次數統計」，只有 Claude Code，還不是時間軸。新指令 `c9watch activity <key>`；它的輸出從第一版就帶 `schema: 1`（和 `watch`、`wait` 一樣），不用等 M4。檢查裡的欄位名（`events`、`kind`）是提案；開工時改名，就在同一個 PR 改這條檢查並記進決策紀錄。
    - 順序：第 1 題選 C，所以這一項排在 adapter 契約（M7）之前。兩家各寫一次擷取，放在各自 provider 的模組裡；M7 再把它搬進 adapter（工時已算在 M7）。
    - 驗收內容：用兩家的語料（M3）呼叫真的 `activity` 入口，核對事件順序、檔案、指令、subagent、等待時間和成本；指令的參數照現有隱私規則處理；兩份 golden 由 `cli_golden` 測試比對。
    - 給 owner 看：session 卡片展開後的時間軸（畫面驗收要在 Mac 上做）。agent 工時 16–24 h。
- [ ] M14 [階段 1] 超過保留期也查得到 — 完成條件：`git grep -q 'fn history_survives_transcript_cleanup' origin/main -- src-tauri/core && git cat-file -e origin/main:docs/local-index.md`
    - 範圍，照第 7 題的決定：c9watch 自己長期存索引和活動摘要，不存對話內容。開工第一步：列出每個 provider 的歷史、搜尋和「來源被刪掉之後」的現況（今天歷史和全文搜尋已合併 Claude Code、Codex、Cursor、Pi；Claude Code 預設 30 天刪紀錄；其他 3 家的保留行為還沒查；現有的 Codex 加速快取 `~/.codex/c9watch-archive-cache.json` 含訊息文字，來源刪掉後它留不留也還沒查）。
    - 驗收內容：那個測試真的做「匯入 → 刪掉來源檔 → 重開」，之後歷史列表、成本和活動摘要仍讀得到；保留天數和「清空」各有測試；文件寫明存了什麼、放哪裡、怎麼刪。
    - 給 owner 看：設定頁的保留天數和清空按鈕（畫面驗收要在 Mac 上做）。agent 工時 14–20 h。
- [ ] M2 [階段 2] harness 健康檢查：`c9watch doctor` 和相容表 — 完成條件：`j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/doctor.json) && jq -e '(.providers | length) >= 5 and (.providers | map(.provider) | unique | length) == (.providers | length) and all(.providers[]; (.provider | type == "string" and length > 0) and (.verifiedVersion | type == "string") and (.state | IN("verified", "unverified", "unreadable", "notInstalled")))' <<<"$j" >/dev/null && git grep -q 'fn unreadable_source_is_not_shown_as_a_status' origin/main -- src-tauri/core`
    - 範圍：每個 provider 回報機器上的版本、最後驗證過的版本、狀態。分清 3 種情況：(a) 不認得但無害的紀錄類型：計數並顯示，狀態照常；(b) 判斷狀態需要的資料讀不懂：該 session 顯示「不確定」，不顯示看似確定的狀態；(c) 整個來源讀不到：標「讀不到」。M3 的每日檢查這時把落後的版本也寫進 `doctor`。
    - 驗收內容：用固定語料各重播 (a)(b)(c) 一次，Monitor、`list` 和通知都反映出來（「不確定」的 session 不發「等你」通知）；`doctor.json` 的 golden 由 `cli_golden` 測試比對；設定頁有一區；Monitor 在「未驗證」時有一行提示；相容性頁由同一份資料產生。
    - 給 owner 看：`c9watch doctor` 的輸出和設定頁那一區（畫面驗收要在 Mac 上做）。agent 工時 10–14 h。
- [ ] M4 [階段 2] CLI 契約 v1 — 完成條件：`j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/list.json) && jq -e '.schema == 1' <<<"$j" >/dev/null && git cat-file -e origin/main:docs/schema/list.schema.json && git grep -q 'fn unknown_subcommand_exits_nonzero' origin/main -- src-tauri`
    - 範圍，照第 9、10 題的決定（這一項就定 v1；JSON 的狀態值照現在的凍結）。開工第一步：列出每個指令的輸出是物件、陣列、NDJSON 還是文字。規則：物件輸出（`list`、`status`…）直接加 `schema` 欄位，只加不改；陣列輸出（例如 `history`，現在直接印陣列）不改形狀，另給 opt-in 的 `--envelope` 印 `{schema, items}`；NDJSON（`watch`）每行已有 `schema`。M13 的 `activity` 已經帶 `schema: 1`，這裡補它的 schema 檔。
    - 範圍（續）：`c9watch schema <指令>` 印欄位定義；`stop` 加收 `provider:id` 當定址方式，能停的範圍不變（今天只有 Claude Code 的 session 能停）；不認得的子指令報錯並回傳非 0（現在 GUI 版會直接開 app，腳本會卡住）。
    - 驗收內容：每個承諾的輸出都有 schema 檔，golden 用 schema 驗過；`c9watch schema <指令>` 對每個指令實跑一次；5 個 provider 都有 `list` 的 golden；既有腳本的寫法（例如 `history | jq '.[]'`）不壞；`stop` 用舊的 PID 和新的 `provider:id` 都測過，包含該拒絕的情況（不是 Claude Code、PID 已換人）；「不認得的子指令」用入口的單元測試驗，不實際開 app；文件只留一套狀態名稱（清掉 `NeedsPermission`）。
    - 給 owner 看：`docs/cli-contract.md` 和一個用 `wait` 寫的範例腳本。agent 工時 14–18 h。
- [ ] M7 [階段 2] provider adapter 契約 — 完成條件：`(for f in src-tauri/core/src/session/enrichment.rs src-tauri/core/src/session/conversation.rs src-tauri/src/polling.rs; do git cat-file -e origin/main:$f || exit 1; done) && git cat-file -e origin/main:docs/adding-a-provider.md && n=$(git grep -c 'SessionProvider::' origin/main -- src-tauri/core/src/session/enrichment.rs src-tauri/core/src/session/conversation.rs src-tauri/src/polling.rs | awk -F: '{s+=$NF} END {print s+0}') && test "${n:-99}" -le 10`
    - 範圍：一個 trait 加能力宣告（能不能跳回、停止、改名；有沒有等待訊號、subagent、成本、歷史、活動；資料來自檔案還是資料庫）加註冊表。各 provider 的分支收進自己的 adapter。寫這份檔時這 3 個檔有 71 行含 `SessionProvider::`（38＋19＋14）。同時寫「怎麼加一個 provider」一頁（第 18 題的決定）。另外把 M13 兩家的活動擷取搬進 adapter。
    - 驗收內容：M3 的語料測試、M4 的 golden 和 M13 的 `activity` golden 在重構前後都全過，golden 檔沒有改動；有一個測試註冊一個假的 provider，只動 adapter 目錄和註冊表。這條檢查要求那 3 個檔還在；重構如果把它們改名或搬走，就在同一個 PR 改這條檢查的路徑並記進決策紀錄，審查者改數整個 `src-tauri/` 在 adapter 目錄以外的行數。
    - 給 owner 看：重構前後對同一份語料跑 `c9watch list`，diff 是空的；加上那一頁文件。agent 工時 24–36 h，再加搬 M13 的 8–12 h。整份 roadmap 最大的一項。
- [ ] M8 [階段 3] OpenCode 免設定（升成正式支援） — 完成條件：`t=$(git show origin/main:docs/accuracy-matrix.md) && grep -q -E '^\| OpenCode .*✅ Working' <<<"$t" && git cat-file -e origin/main:src-tauri/core/tests/fixtures/cli-golden/list-opencode.json`
    - 範圍，照第 6 題的決定（直接讀本機資料庫，免設定，升成正式支援）。用新契約重寫 OpenCode：唯讀開啟本機資料庫；準確度表加 OpenCode 一列。準確度表的文件由 `accuracy_matrix.rs` 的測試比對，所以多一列就一定有對應的測試。
    - 驗收內容：在沒有設定 server 網址的隔離環境，用一份資料庫語料，掃描入口找得到指定的 session，狀態正確，同一個 session 出現在 Monitor；資料庫被 OpenCode 鎖住或 schema 不認得時走 M2 的「讀不懂」。
    - 給 owner 看：開 OpenCode 不用設定就出現在 Monitor（畫面驗收要在 Mac 上做）。agent 工時 10–14 h。
- [ ] M9 [階段 3] 用新契約加第 6 個 harness — 完成條件：`j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/list-copilot.json) && jq -e '(.sessions | length) >= 1 and all(.sessions[]; .provider == "copilot" and (.status | type == "string"))' <<<"$j" >/dev/null && t=$(git show origin/main:docs/accuracy-matrix.md) && grep -q -E '^\| (GitHub )?Copilot' <<<"$t"`
    - 範圍，照第 5 題的決定：GitHub Copilot CLI。開工第一步：重讀 Copilot CLI 的官方文件，確認紀錄檔位置和 hook 事件。規劃時這部分是二手整理，沒有重讀；和文件不符就停下來問 owner。
    - 驗收內容：加這個 provider 的 PR 改動 12 個檔以內（`gh pr view <PR> --json files --jq '.files | length'`）；有版本標記的語料進 M3 的資料夾；準確度表每一格有測試或明寫不適用。
    - 給 owner 看：開 Copilot CLI，session 出現在 Monitor（畫面驗收要在 Mac 上做）。agent 工時 12–18 h。
- [ ] M5 [階段 3] CLI 裝了就能用 — 完成條件：`k=$(gh api repos/minchenlee/homebrew-tap/contents/Casks/c9watch.rb --jq .content) && d=$(base64 -d <<<"$k") && grep -q -E '^[[:space:]]*binary "' <<<"$d" && (for a in claude-code codex cursor pi; do git cat-file -e origin/main:docs/agent-guides/$a.md || exit 1; done)`
    - 範圍：brew 安裝後 `c9watch` 直接在 PATH（現在 cask 只有 `app`，要手動 symlink）；給 Claude Code、Codex、Cursor、Pi 各一份使用指引（現在只有 Claude Code 的 skill）。Linux arm64 的 CLI 從 v0.12.0 就有發布，這裡只補一次 arm64 Linux 的實裝驗證（第 11 題的決定）。
    - 驗收內容：在乾淨環境 `brew install --cask` 候選 cask 後 `command -v c9watch` 有值；arm64 Linux 上用 `install-cli.sh` 裝好並跑 `c9watch list`（CI 的 arm runner 或容器）；4 份指引裡的每個範例指令都照著跑過一次。
    - 注意：改 homebrew tap 是對外動作（硬停止），由 owner 做，或 owner 同意後才做。`brew` 的驗收要在 Mac 上做。這條檢查要有 `gh`。agent 工時 5–7 h。
- [ ] M6 [階段 3] macOS widget 進發布版，收尾 #154 和 #152 — 完成條件：`X="${APP:-/Applications/c9watch.app}/Contents/PlugIns/c9watch-widget.appex"; test -d "$X" && s=$(codesign -dvv "$X" 2>&1) && grep -q 'Authority=Developer ID Application' <<<"$s" && e=$(codesign -d --entitlements - "$X" 2>/dev/null) && grep -q 'application-groups' <<<"$e"`
    - 範圍，照第 12、16 題的決定。widget：簽章、app group 名稱、CI 打包。先在 CI 試簽一次；碰到 Apple Developer 帳號就停下來問 owner。這條檢查只讀簽章資訊，不執行 app；它要在 Mac 上跑，驗候選版時用 `APP=<路徑>` 指定。
    - 範圍（續）：#154（跳到正確的 tmux／Herdr pane；Ghostty 只在唯一分頁時）和 #152（錄影模式）寫這份檔時都和 main 衝突，要先更新分支再重驗。#154 不解 #56：Warp、kitty、WezTerm 仍只到 app。#152 只過濾 Monitor、tray、通知、CLI，不過濾 History、Cost、Memory。
    - 驗收內容：widget 在發布流程產出的 app 裡，簽章有效（`codesign --verify --strict` 和 `spctl -a`），app 和 widget 的 app group 是同一個，用一份已知的快照顯示出資料；#154 的手動驗證表由 owner 跑完（會開視窗，約 15 分鐘）；#152 逐一核對 Monitor、tray、通知、CLI 有過濾，文件寫明 History、Cost、Memory 沒有過濾。
    - 注意：這一項整個要 Mac，部分要 owner。沒有 macOS 的 session 跳過它。agent 工時 6–10 h（widget）＋ 8–12 h（兩個 PR，含解衝突）。
- [ ] M10 [階段 4] 通用回報入口（選用） — 完成條件：`t=$(git show origin/main:docs/accuracy-matrix.md) && grep -q -E '^\| Codex \(hook\) .*✅ NeedsAttention' <<<"$t" && grep -q -E '^\| Grok Build 1\.x \(hook\) .*✅ NeedsAttention' <<<"$t" && git grep -q 'fn unregistered_source_reports_end_to_end' origin/main -- src-tauri/core && git grep -q 'fn the_codex_installer_runs_only_on_its_command_and_is_removable' origin/main -- src-tauri/tests && git grep -q '"origin": "captured"' origin/main -- src-tauri/core/tests/fixtures/hook-events`（2026-12-04 改過：拿掉 `Cursor (hook)` 那一格，加上安裝指令的測試和一組真實錄下的事件；原因記在 decisions 的 `## M10`） ⏸ 卡在 Grok Build：Codex 0.174.0 的真實事件已錄到並重播（`captured-2026-12-04`），Grok Build 還沒錄到（錄製的 Mac 沒有安裝），所以它的 adapter、重播、hook 列和檢查都還沒有。另外沒做完、但不是卡住的原因：兩張新視覺測試的基準圖（macOS workflow）、Swift widget 的改動沒在 macOS 編譯、新的畫面字串等 owner 核准（同 decisions `## M10` 的「Still unmet」）
    - 範圍，照第 3 題的決定（使用者自己選擇安裝；只回報狀態，不回答；免安裝仍是預設）。`c9watch report`：harness 的 hook 用 1 行指令回報「等你核准／做完了／結束」。先接 Codex；第二家是 Grok Build（2026-12-04 owner 決定由它取代 Cursor），等 owner 的 Mac 錄到真實的 Grok Build hook 事件後再接，那時再把它的 hook 列加進準確度表和這條檢查。Codex 另有選用的安裝指令 `c9watch report --install codex`（只在使用者自己執行時寫入 `~/.codex/hooks.json`，可 `--uninstall`、`--dry-run`）。今天的缺口：Codex 升級權限的指令靠 35 秒猜測，沒有標記的核准（例如 `apply_patch` 寫到可寫範圍外）看不到；Cursor 的等待完全看不到。（Codex 的 `request_user_input` 和 `request_permissions` 今天已經是即時的。）
    - 驗收內容：用真實的 hook 事件重播（Codex；Grok Build 等錄到事件後），經 `report` 走到同一個 session 的狀態：進入等待、核准後離開等待、一般工具事件不誤報。另有一個沒有 adapter 的來源，只靠 `report` 出現在 `list`：有身分、狀態會更新、結束或過期會消失。準確度表上免安裝的那兩格（⚠️、❌）保留不動，另加 hook 列。
    - 給 owner 看：裝了 hook 的 Codex 一要求核准，c9watch 立刻顯示。agent 工時 16–22 h。
- [ ] M11 [階段 4] 提醒規則 — 完成條件：`d=$(git show origin/main:docs/cli-events.md) && grep -q '"event":"alert"' <<<"$d" && git grep -q 'fn alert_rules_replay' origin/main -- src-tauri/core`
    - 範圍，照第 2 題的決定（看、通知、跳回、停止，再加提醒規則；不回答權限）。4 條規則，都可以關：工作中但 N 分鐘沒有新紀錄、等使用者超過 N 分鐘、單一 session 花費超過設定值、以錯誤結束。走現有通知，`watch` 多一種 `alert` 事件。開工第一步：列出每條規則的資料來源和支援的 provider（成本今天只有 Claude Code、Codex、Pi；「以錯誤結束」的訊號還沒調查）。沒有資料的 provider 明寫「不適用」。
    - 驗收內容：用假時鐘重播 4 條規則，各驗：會觸發、關掉就不觸發、重複輪詢不重複發、事件內容符合 schema；通知入口有收到。
    - 給 owner 看：設定頁的提醒規則區，和一則真的通知（要在 Mac 上做）。agent 工時 12–16 h。
- [ ] M12 [階段 4] 關係樹：`c9watch tree` — 完成條件：`j=$(git show origin/main:src-tauri/core/tests/fixtures/cli-golden/tree.json) && jq -e '.schema == 1 and (.roots | length) >= 1 and any(.roots[]; (.children // []) | length >= 1)' <<<"$j" >/dev/null`
    - 範圍：把 subagent、agent-team teammate、Codex thread 合成一棵樹。Monitor 可以照樹看；`wait --children` 等一棵樹做完。欄位今天都在（`parentThreadId`、`rootSessionId`、`teammate`），只是沒有合起來。
    - 驗收內容：固定資料含 subagent、teammate、Codex thread 各一，CLI 和 Monitor 的父子關係一致；子項還在工作時 `wait --children` 繼續等。
    - 給 owner 看：Monitor 的樹狀檢視（畫面驗收要在 Mac 上做）。agent 工時 10–14 h。
- [ ] M15 [階段 5] v1.0：穩定承諾 — 完成條件：`n=$(gh release view v1.0.0 -R minchenlee/c9watch --json assets --jq '.assets | length') && test "${n:-0}" -ge 1`
    - 進場條件（發版前由審查者逐條核對，寫進驗收報告）：(1) 相容表上列為正式支援的 provider 全部是「已驗證」；(2) 連續 30 天沒有新的「狀態說錯」issue（`gh issue list -R minchenlee/c9watch --state all --limit 200 --search "created:>=<日期>"`，人工分類）；(3) `docs/schema/` 兩個月內沒有破壞性修改（`git log --since="2 months ago" -- docs/schema/`）。
    - 這條檢查只在發版後才會過。發版是硬停止，由 owner 決定。agent 工時 6–8 h，另外等 30 天。

## 預先決定

<!-- owner 在 2026-12-04 回答了這 19 題。這裡只留題目和決定。 -->

1. **主軸的順序**
   - 決定：C — 先做追蹤（活動時間軸、長期歷史）。
   - 影響：里程碑的順序改成 M1 → M3 → M13 → M14 → M2 → M4 → M7 → 其餘。代價：改版警報（M2）較晚；M13 的程式要在 M7 多搬一次（估多 8–12 h）。

2. **「監督」做到哪裡**
   - 決定：B — 看、通知、跳回、停止（範圍不變），再加「提醒規則」（卡住、等太久、花太多、出錯結束）。不回答權限。

3. **通用回報入口（選用的 hook）**
   - 決定：B — 做一個通用的 c9watch report。使用者自己選擇安裝。只回報狀態，不回答。免安裝仍是預設。

4. **改版檢查做多深**
   - 決定：A — 每天比對版本號，加上用語料重跑測試。免費。

5. **下一個支援的 harness**
   - 決定：A — GitHub Copilot CLI。

6. **OpenCode 要不要升成正式支援**
   - 決定：A — 改成直接讀本機資料庫，免設定，升成正式支援。

7. **追蹤：c9watch 要不要自己存資料**
   - 決定：B — 長期只存索引和摘要，不存對話內容：每個 session 的標題、專案、時間、花費、改了哪些檔、跑了幾個指令。

8. **追蹤：做深還是做廣**
   - 決定：A — 做深：每個 session 的活動時間軸、等了使用者多久、花多少。先做 Claude Code 和 Codex 兩家。不拼歷史瀏覽支援幾種 agent。

9. **CLI 契約什麼時候定**
   - 決定：A — 在 M4 就定 v1 契約：輸出有版本號，有機器可讀的欄位定義。破壞性修改要升版本號，舊欄位至少保留 2 個小版本。

10. **狀態名稱**
   - 決定：A — JSON 值照現在的凍結，只清掉文件裡過時的 NeedsPermission。畫面用字另外處理，不在這份 roadmap。

11. **平台**
   - 決定：A — 維持現狀：桌面 app 只有 macOS，CLI 有 macOS 和 Linux。只補一次 arm64 Linux 的實裝驗證。Windows 等有貢獻者再說。

12. **macOS widget 什麼時候對外**
   - 決定：A — 排進 M6。先在 CI 試簽一次。需要到 Apple Developer 網站操作時，停下來找 owner。

13. **發版節奏和版本號**
   - 決定：B — 每個階段做完才發。
   - 影響：每個階段一個驗收點，共 5 次。第一版仍是 v0.13.0，等階段 1 全做完才發；它也包含 main 上還沒發布的 commit。之後的版本號在發版時決定。

14. **本機以外的 agent**
   - 決定：A — 到 v1.0 前只做本機。

15. **手機／網頁端的 3 個舊 issue**
   - 決定：A — 功能留著但不投資。3 個 issue 關掉，各留一句說明。
   - 影響：#11、#15、#16 要關掉並各留一句說明。這是對外動作，不在任何里程碑裡；留言文字先給 owner 看過，由 owner 送出或同意後才送。

16. **兩個沒合併的 PR：#152、#154**
   - 決定：A — #154 排進 M6 做完（「監督」的跳回去）。#152 更新後合併。

17. **成效怎麼量**
   - 決定：A — 只用公開數字，加上維護者自己的使用紀錄（每週記一次「c9watch 這週說錯幾次」）。

18. **要不要開放別人加 provider**
   - 決定：A — adapter 契約做完後，寫一頁「怎麼加一個 provider」，收 PR。

19. **對外的一句話定位**
   - 決定：A — 沿用 README 現在的第一句。adapter 契約（M7）做完後，照「已驗證的 harness 清單」改寫。不寫「任何 harness」。文案由 owner 定。

## 授權範圍

<!-- 提案，owner 還沒有逐條確認。agent 可以自己決定、而且可以退回的事。 -->

- 修 bug、重構、測試、語料、內部文件。開分支和 PR。
- 技術棧內的套件選擇（免費、不需要帳號的）、檔案結構、內部命名、adapter 契約的內部設計。
- CLI：加新欄位和新指令（只加不改）。
- 語料：只收去掉私人內容的紀錄。路徑、prompt、檔案內容換成假資料。
- 文件和介面文字的草稿。UI 草稿到驗收點才給 owner 看。
- 沒寫到的事：選可以退回的做法，記進決策紀錄，繼續做。

## 硬停止

<!-- 提案，owner 還沒有逐條確認。碰到就停下來問 owner。 -->

- 發版：推 tag、發 GitHub release、改 homebrew tap。
- 直接 push 到 main。
- 花錢；呼叫沒有每日上限的付費 API；把金鑰放進 CI；Apple Developer 帳號的任何操作。
- 對外：發文、寄信、發布頁面、在 GitHub 開、回或關 issue、在 PR 留言給外部貢獻者。
- 刪除無法重建的資料。
- 金鑰、權限、帳號。
- 改 owner 同意過的方向或範圍，包括：加回「回答權限」「傳訊」「spawn」；UI 重排；改畫面上的狀態用字；改預設介面。
- 安裝時自動改使用者的 harness 設定檔。hook 一律由使用者自己選擇安裝。
- c9watch 自己長期保存對話內容（超出第 7 題的決定）。現有的 Codex 加速快取（`~/.codex/c9watch-archive-cache.json`）不算，但不能擴大它的內容。
- CLI 契約 v1 定下來之後的破壞性修改。
- 加遙測。

## 為什麼這樣排

**階段 1「地基和追蹤」：M1、M3、M13、M14（約 43–62 h）。做完發第一版 v0.13.0。**
- M1 文件和 CLI 說明跟上現況：最便宜，而且每一項都是「說的和做的不一樣」。
- M3 回歸語料和每日改版檢查：有了語料，M13 的時間軸和之後的 adapter 重構（M7）才有東西可以重播。
- M13 活動時間軸：「追蹤 agent 所作所為」的字面意思。第 1 題選了先做追蹤，所以提前到這裡。
- M14 超過保留期也查得到：要先有 M13 的摘要，才有東西可以存。

**階段 2「說實話、定契約、改架構」：M2、M4、M7（約 56–80 h）。**
- M2 harness 健康檢查：目標句的第一個條件。準確度表驗證的是 Pi 0.87.1，Pi 已經出到 1.3.0，沒有任何地方會告訴使用者。
- M4 CLI 契約 v1：要在重構 adapter 和加新 provider 之前凍結。這樣重構前後的輸出可以逐字比對。
- M7 provider adapter 契約：以前加一個 provider 要改 26–70 個檔、2,277–6,952 行。不改架構，「接得上新 harness」每次都是一個月的工。

**階段 3「接得上、好安裝」：M8、M9、M5、M6（約 41–61 h）。**
- M8 OpenCode 免設定：用一個已經支援一半的 harness 驗證契約，風險比直接加新的低。
- M9 用新契約加第 6 個 harness：這是「接得上新 harness」的證明：用數字（改幾個檔）說話。
- M5 CLI 裝了就能用：「對 agent 方便」的第一步是 agent 找得到這個指令。
- M6 macOS widget 進發布版，收尾 #154 和 #152：已經做完 9 成的「對人方便」。M5、M6 和 M7 沒有相依；有 Mac 的 session 可以提前做。

**階段 4「監督」：M10、M11、M12（約 38–52 h）。**
- M10 通用回報入口：harness 的檔案格式是內部的，會變；hook 是各家有文件的介面。兩條腿走：免安裝讀檔，加上選用的 hook。
- M11 提醒規則：「監督」現在只有「等你」和「回覆好了」兩種通知。卡住和超支是另外兩種最常見的出事。
- M12 關係樹：agent 派 agent 之後，「誰派誰」是看懂現場的前提。

**階段 5「可以依賴」（v1.0）：M15（約 6–8 h，另外等 30 天）。**
- M15：1.0 的意思是別人可以依賴它。條件都是可以量的。

順序的 5 個規則：
1. 追蹤先做（第 1 題的決定）：M13、M14 在 M2 之前。
2. 先有語料，再做會被重構的功能：M3 在 M13 和 M7 之前。
3. 先定契約再動架構：M4 在 M7 之前。
4. 用已經支援一半的東西驗證新架構：M8 在 M9 之前。
5. 監督功能排在 adapter 之後：M10–M12 都用到「每個 provider 宣告自己有什麼能力」。

合計（估計，沒有量過）：agent 工時約 180–260 小時。owner：5 次階段驗收；另外 M6 的 #154 手動驗證約 15 分鐘，widget 簽章如果要到 Apple Developer 網站操作約 20 分鐘。

## 不做什麼

- 不做「回答權限」、傳訊、spawn、編排（#250 的決定；第 2 題再確認過）。
- 不做 MCP server。agent 的介面只走 CLI。
- 不做外掛機制（#252 已移除；第 18 題）。
- 不拼「歷史瀏覽支援幾種 agent」（已經有工具支援 50 種以上；第 8 題）。
- 不做雲端 session 和多機彙整（到 v1.0；第 14 題）。
- 不做 Windows 版和 Linux 桌面 app（第 11 題）。
- 不投資手機／網頁端（第 15 題）。
- 不做 launcher、worktree 管理、終端多工。
- 不做 UI 重排和新外觀（不在這份 roadmap）。
- 不排 OTel 接收器和 ACP client。OTel 沒有即時的「等你」訊號。ACP 是給「我開的 session」用的，不能旁觀別人開的（2026-12-04 讀官方文件）。
- 不長期保存對話內容，不加遙測（第 7、17 題）。現有的 Codex 加速快取維持原樣。

## 風險

| 風險 | 影響 | 對策 |
|---|---|---|
| harness 把 session 資料搬到雲端、加密，或改格式 | 讀檔這條路失效 | M2 讓 c9watch 說「讀不懂」；M10 加一條有官方文件的 hook 入口 |
| harness 改名或換代 | provider 名稱和偵測規則過期 | 名稱和規則放資料檔，不寫死；每日改版檢查 |
| 改版警報（M2）排在追蹤之後 | 階段 1 期間，harness 改版弄壞判斷仍不會被發現 | M3 的每日版本比對先上；M2 是階段 2 的第一項 |
| M13 做在 adapter 契約之前 | 活動擷取要在 M7 多搬一次 | 兩家的擷取各自收在 provider 的模組裡；M7 用 M13 的 golden 把關 |
| 各 harness 把自己的多 session 檢視做好 | 只用一家的人不需要 c9watch | 守住 3 件事：跨 harness、給 agent 的 CLI、公開的準確度表 |
| hook 式的同類工具先做到跨 harness 加可回答 | 「需要你」這一塊被比下去 | 不比回答。比免安裝、準確度、活動時間軸 |
| adapter 重構（M7）弄壞狀態判斷 | 準確度退步 | 先有語料（M3）和契約 golden（M4）才動 |
| 一個人維護 6 個以上 provider | 追不上改版 | 改版檢查自動化；收外部 provider PR；不追廣度 |
| 每次發版都要 owner 同意 | 節奏卡在 owner | 每個階段一個驗收點，一頁報告 |
| 估時沒有量過 | 進度會滑 | 每個階段結束時用實際工時更新這份檔 |

## 怎麼量成效

| 子目標 | 指標 | 寫這份檔時 | 目標 |
|---|---|---|---|
| 跟得上改版 | `doctor` 裡「未驗證」的 provider 數；落後天數 | 沒有這個數字 | ≤ 1 個；每個 ≤ 14 天 |
| 跟得上改版 | 讀不懂時有沒有顯示「不確定」 | 沒有這個狀態 | 3 種情況都有重播測試（M2） |
| 接得上新 harness | 加一個 provider 改動的檔案數 | 26–70 個檔 | ≤ 12 個檔 |
| 檢視 | 準確度表（5 列來源 × 6 種情況＝30 格；Claude Code 佔 2 列；沒有 OpenCode 列） | ✅ 26、⚠️ 1、❌ 1、不適用 2（不適用的 2 格沒有測試） | 免安裝的列：不退步，加 OpenCode 一列。裝了 hook 的列（新增）：全部 ✅。免安裝的 ⚠️ 和 ❌ 不會因為 hook 消失，要分開列 |
| 監督 | 每月新開的「狀態說錯」issue 數 | 14 個 issue 裡 5 個是這一類 | 連續 30 天 0 個 |
| 追蹤 | 有活動時間軸的 provider 數 | 0 個（次數摘要：1 個，Claude Code） | ≥ 2 個 |
| 追蹤 | 來源被刪掉後還查得到的資料 | 沒有 | 索引和活動摘要（第 7 題） |
| 對人方便 | 從安裝到看到第一個 session 的步驟數 | 2（裝、開）；widget 要自己 build | 2；widget 內建 |
| 對 agent 方便 | CLI 破壞性修改次數；不認得的子指令是否回傳非 0 | 沒有契約；會開 app | 0 次；回傳非 0 |
| 人和 agent 真的做得到（不用遙測） | 每個階段結束時跑 3 個固定任務並記錄：(1) 人從一則通知找到正確的 session；(2) 一個沒看過 c9watch 的 agent 只靠文件完成 `list` → `wait`；(3) 人和 agent 各看一個「不確定」的 session，看得出 c9watch 沒把握（M2 之後） | 沒有紀錄 | 3 個任務都成功；失敗就記原因 |
| 大家想用 | 星數、每版 30 天下載數、外部 PR 數 | 139 星；v0.11.1 累計下載 602 次 | 只觀察，不設目標（第 17 題） |
