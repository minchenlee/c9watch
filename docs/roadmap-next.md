# c9watch 下一階段路線圖：效能、harness、UX、長時間無人值守（草案）

> **狀態（2026-12-06）：** 提案，等 Min 同意。同意前只做量測和不動行為的準備工作；大改動、合併、發版都等 Min。
> 基準：`main` 在 `2cdcda5`（v0.12.0 之後 50 個 commit 未發布）。上一份路線圖 `docs/roadmap-2026-12.md` 的 M1–M14 大多已過完成條件；它剩下的 M3（等排程跑）、M5（cask）、M15（等「發」）照舊，M6 照 Min 的決定跳過。這份不取代它，是接在它後面的下一輪。

## 一句話

**先量，再拿最大的兩個槓桿：把偵測改成事件驅動（效能和延遲一次解決），和做一個「需要你」的收件匣（UX）。harness 先把已支援的做準，新的只加 1–2 家。**

排序原則：Min 之後會降 AI 方案，所以 (1) 影響大的先做；(2) 需要強模型的大重構（R2）趁現在做；(3) 每一項都切成小 PR、有可重跑的完成條件，之後用較便宜的模型也接得下去。

## 我對「可以長時間自主跑」的理解

兩個意思都照顧到：
1. **c9watch 自己**連續開好幾天不變慢、不吃記憶體、睡眠喚醒後自己恢復（R3）。
2. **使用者的 agent 長時間自主跑**時，c9watch 是那個不用盯著也放心的工具：卡住、等太久、花太多會叫你，回來時有一份「你不在時發生了什麼」（R4、R6）。

如果你指的是別的（例如「這份路線圖要能讓 agent 長時間自己做」），告訴我，我調整。不過這份已經照「agent 可以一項一項自己做」的格式寫。

---

## 已經量到的（2026-12-06，雲端 Linux 容器，release 版 CLI）

這些是第一輪，不是 Mac 上的數字，但足以看出方向。

| 量什麼 | 結果 | 說明 |
|---|---|---|
| `c9watch list`，**完全沒有 session** | 0.37–0.38 s，子行程峰值記憶體約 120 MB | 一次 `list` 會啟動 `claude` 4 次：`claude --version` 2 次、`claude agents --json` 2 次。都是 Node 行程，時間和記憶體幾乎都花在這裡。 |
| `c9watch cost`，2000 個 session、399 MB 紀錄 | 第一次 0.47 s，第二次 0.03 s | 快取有效。 |
| `c9watch search`，同上 | 0.64 s | 可接受；真實使用者可能有數 GB，要再量。 |
| 桌面 app 的輪詢 | 固定每 3.5 秒一次完整偵測＋整理，沒有檔案監看 | 狀態變化到畫面／通知的延遲最多 3.5 秒以上；閒置時也一直在做事。`claude agents --json` 在 app 裡有 120 秒快取，但只要 session 清單變動就會重抓。 |

還沒量、要在 Mac 上量的：app 閒置 CPU 和記憶體、24 小時記憶體成長、實際每分鐘啟動幾次 `claude`、前端在 50／200 個 session 時的重繪時間。

---

## 路線圖（照做的順序）

工時是 agent 工時的估計，沒量過。「需要強模型」表示建議在降方案前做。

### R1 量測基線和效能快速修正 — 約 1–2 天，影響：高，風險：低

- 新增 `scripts/bench/`：產生假的家目錄（N 個 session × 每份大小，Claude Code、Codex 各一種），量每個 CLI 指令的時間、峰值記憶體、啟動的子行程數。輸出 JSON，CI 每次跑、只報告不擋（和 M3 的改版表一樣放在摘要）。
- 新增 Mac 用的量測腳本（Min 跑一次或用 Remote Control 跑）：app 閒置 1 小時的 CPU 平均、記憶體、執行緒數、開啟的檔案數；每分鐘啟動 `claude` 的次數；狀態變化到通知的延遲（寫一行紀錄，量到 `watch` 吐出事件的時間）。
- 快速修正（行為不變）：同一次執行只問一次 `claude --version`（用執行檔路徑＋修改時間快取）；`claude agents --json` 一次執行只叫一次；沒有 Claude 行程時不叫。
- 完成條件：`scripts/bench` 在 CI 產出報告；空家目錄的 `list` 只啟動 ≤ 1 次 `claude`（用測試計數，不靠計時）。

### R2 事件驅動的偵測 — 約 4–6 天，影響：最高，風險：中，需要強模型

- 用 macOS FSEvents（`notify` crate）監看各 harness 的紀錄目錄；行程結束用 kqueue 的 `NOTE_EXIT`；只有「有東西變了」的 session 重新整理。輪詢保留當後備，放慢到 15–30 秒。
- 前端只收變動的 session（diff），不是每次整份。
- 好處：通知從「最多 3.5 秒」變成「1 秒內」；閒置時幾乎不做事；session 多時不會線性變慢。
- 前提：上一輪的語料和 golden（M3、M4、M7）要全綠才動；重構前後同一份語料的 `list` diff 為空。
- 完成條件：延遲測試 p95 < 1 s；Mac 閒置 CPU 平均 < 0.5%（R1 的腳本量）；語料和 golden 測試不改動全過。

### R3 長時間無人值守的穩定性 — 約 2–3 天，影響：高，風險：低

- 24 小時 soak 測試：用假的 harness 持續寫紀錄、開關行程，記錄記憶體、檔案數、執行緒數的趨勢；有成長就是漏。
- 睡眠喚醒、網路斷線、紀錄目錄被刪或換位置、harness 半途升級時，自己恢復，不需要重開 app。
- 長期資料（本機索引、Codex 快取）大小有上限和回收。
- 完成條件：soak 測試 24 小時記憶體成長 < 10%、檔案數不成長；睡眠喚醒有一個自動化的重播測試。

### R4 「需要你」收件匣和鍵盤操作 — 約 4–5 天，影響：高，風險：中（UI 改動，要截圖報告）

- 一個依等待時間排序的「需要你」清單：哪個 agent 在等、等了多久、它最後問了什麼，一鍵跳回。選單列圖示顯示數字。
- 全域快捷鍵叫出 c9watch；⌘K 搜尋 session（名稱、專案、harness）；方向鍵在卡片間移動，Enter 跳回。
- 通知加動作按鈕（跳回、稍後提醒）。
- 「你不在時」摘要：離開一段時間回來，列出完成了幾個、失敗幾個、誰在等你、花了多少。
- 照專案規則：每個畫面改動合併前附 Mac 一般視窗大小的修改前後截圖。

### R5 harness：先做準，再加 1–2 家 — 約 5–8 天，影響：中高

先補已支援的缺口（準確度表上的 ❌／⚠️），因為「說錯狀態」比「沒支援」更傷信任：

1. **OpenCode 的「等你核准」**（現在 ❌）：查它的資料庫有沒有權限請求的紀錄。
2. **Cursor 的「等你核准」**（現在 ❌）。
3. **Codex 免安裝的「等你核准」**（現在靠 35 秒猜測）：能不能從新版紀錄讀到明確訊號。

再加新的，建議順序：

| 順序 | harness | 為什麼 | 怎麼接 | 卡在哪 |
|---|---|---|---|---|
| 1 | GitHub Copilot CLI（已有預覽） | 2026 年 4 月 GA，使用者多 | 已有 adapter，缺真實紀錄 | 要一份真實紀錄；Min 沒有訂閱。要確認免費方案能不能用 CLI |
| 2 | Google Antigravity CLI | Gemini CLI 的個人方案 2026 年 6 月移到這裡，有排行把它列第一 | 對話檔是加密的，所以走 `c9watch report` 的 hook 路線（它有官方 hooks） | 要確認 hook 事件能不能分出「等你」；要一份真實錄製 |
| 3 | Gemini CLI／Qwen Code | 格式相近，一個 adapter 兩家 | 讀本機紀錄 | Gemini CLI 是否還值得做，要看 Antigravity 之後的使用量 |
| 之後 | Amp、Factory Droid、Kiro、Aider、Goose | 依需求 | 有人要再做 | — |

Grok Build 維持現狀，等 Min 的 Mac 錄製。

### R6 給長時間自主跑的 agent 用 — 約 3–4 天，影響：中

- 提醒規則（M11 已做）加「重複失敗同一個指令」「長時間沒有進展但在花錢」。
- 每日／每次離開的摘要也能從 CLI 拿到（`c9watch digest --since`），讓 agent 或腳本用。
- 跳回特定 tmux／Herdr pane（PR #154）：它屬於上一輪被跳過的 M6，要不要單獨拿出來做，等 Min 決定。

---

## 怎麼量成效

| 指標 | 現在 | 目標 | 誰量 |
|---|---|---|---|
| 狀態變化到通知 p95 | ≤ 3.5 s＋處理時間（未量） | < 1 s | R1 腳本 |
| app 閒置 CPU 平均 | 未量 | < 0.5% | Mac 腳本 |
| app 記憶體（20 個 session） | 未量 | < 150 MB，24 h 成長 < 10% | Mac 腳本、soak |
| 空家目錄 `list` 啟動 `claude` 的次數 | 4 次 | ≤ 1 次（沒有 Claude 行程時 0） | 測試 |
| `list` 冷啟動（有 Claude） | 0.37 s（Linux） | < 0.1 s（快取命中時） | bench |
| 準確度表的 ❌／⚠️ 格數（正式支援的列） | ❌ 3、⚠️ 2 | 每一格有計畫或明寫做不到 | accuracy_matrix 測試 |
| 有真實語料的 harness | 5 | 7 | corpus manifest |
| 從通知到跳回正確 session 的步驟 | 未量 | 1 步 | 手動 3 個固定任務 |

## 競品現況（摘要）

- **Claude Code 內建的 agent view**（2026-05 研究預覽）：`claude agents` 一個畫面看所有背景 session，分「需要你／工作中／完成」，**可以直接在列表裡回答**。只支援 Claude Code。這是最直接的威脅：單用 Claude Code 的人可能不需要 c9watch。c9watch 的差異：跨 harness、免安裝、不管 session 從哪裡啟動、活動時間軸、成本、給 agent 用的 CLI。
- **Claude-Code-Agent-Monitor**（GitHub ★1.2k）：Node＋React 網頁儀表板，靠 hooks，支援 Claude Code、Codex、Cursor，有 Kanban。比 c9watch 重，要裝 hook。
- **kibitz**（★491）：把 agent 的動作即時解碼成動態消息。
- **purplemux、Gilvt、agent-console** 等：都是「從我這裡啟動 session」的終端機管理器，和 c9watch 免綁定的定位相反。
- **so-agentbar、WhereMyTokens、marmonitor**：選單列／tray／tmux 狀態列的小工具，只做 Claude Code＋Codex。

結論：c9watch 在「跨 harness、免安裝、準確」上領先，在「快」和「需要你時的操作」上沒有明顯優勢。R2 和 R4 就是補這兩塊。

## 要 Min 決定的事

1. **這個順序可以嗎？**（R1 → R2 → R3 → R4 → R5 → R6）
2. **要不要在列表裡回答 agent？** 上一輪決定「不回答權限」。Claude Code 自己的 agent view 已經能回答，這是它最強的一點。維持不做，c9watch 就專心在「告訴你、帶你回去」。
3. **新 harness 先做 Antigravity CLI 還是先補 Copilot 真實紀錄？** 兩個都要一份真實錄製。
4. **PR #154（跳到 tmux／Herdr pane）要不要從 M6 拿出來單獨做？**

## 規則（沿用）

- 一律開分支和 PR；沒有 Min 同意不合併、不發版、不推 tag、不改 homebrew tap。
- UI 改動合併前附修改前後截圖（Mac 一般視窗大小）。
- 量測腳本不送任何資料出去，不加遙測。

## 來源

- Claude Code agent view：https://claude.com/blog/agent-view-in-claude-code 、https://code.claude.com/docs/en/agent-view.md
- Antigravity CLI hooks：https://antigravity.google/docs/hooks?tab=cli ；對話檔加密：https://github.com/mjacobs/agy-reader
- CLI agent 排行（方向參考，來源多為廠商部落格）：https://www.morphllm.com/best-ai-cli-tools-2026 、https://devtoollab.com/blog/top-cli-ai-coding-agents
- 競品：https://github.com/hoangsonww/Claude-Code-Agent-Monitor 、https://amux.io/guides/best-claude-code-session-managers-2026/
