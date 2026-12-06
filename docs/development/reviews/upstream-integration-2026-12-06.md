# 上游整合与功能回归核对（2026-12-06）

## 整合范围与取舍

- 本地基线：`e8cbcaf0`（v0.4.12，fork `main`）。
- 第一轮整合：`3c94aa8b` 合入 `julyx10/lap` 的 `b05daf2c`（标签树与元数据改进）。
- 第二轮目标：上游 `f40a8eee`（2026-12-03），自 `b05daf2c` 起 49 个提交，区间 176 个文件、+16517/−8524；本轮合并结果相对 `3c94aa8b` 为 184 个文件、+16405/−8108。
- 默认采用上游实现，只在保留 fork 新增或改进功能时做兼容适配；上游已退役、fork 也已移除的机制不因相邻冲突重新启用。

## 合并中的实质适配

| 范围 | 直接合并的问题 | 最终处理 |
| --- | --- | --- |
| 数据库版本 | fork 迁移 21–24 与上游新增的 21–25 编号冲突 | 保留 fork 21–24；上游 21–25 顺延为 25–29（层级标签、存储元数据标题、标签来源、搜索排除索引、首次入库时间 `added_at`），最新版本 29。各迁移与 OCR/DLNA/删除测试夹具补齐 `atags`、`afolders`、`media_states`、`acollections_files`、`ocr_index`、`ocr_annotations`、`ai_index_profiles` 等表。 |
| 地点模型 | 上游仍使用扁平 `location_cc/admin1/name` 参数，fork 已改为结构化 `locationNodeId` | 保留 `t_map` 结构化节点与谓词；`QueryParams` 同时接受上游参数，并为 `location_admin1`/`location_name` 加 serde 默认值；智能规则 `location` 只接受节点 id，删除扁平模型下已退役的分组测试。 |
| 搜索 | 上游把搜索移入工具栏并新增作用域结果，fork 有侧栏搜索面板 | 两套入口共存，共享 `libConfig.search.searchText` 与结果快照；侧栏统计与集合/智能查询显式清空 `browserFilters` 与 `searchFileType`；智能相册绕过浏览器筛选。 |
| 扫描恢复 | 上游以标记文件驱动中断扫描恢复，fork 曾用崩溃追踪 | 采用上游 `showIndexRecoveryMsgbox`/`skipFiles` 流程，移除 fork 的 `recoverySkipFilePath`/`clearIndexRecoveryInfo` 旧路径。 |
| 文件菜单 | 上游精简菜单（移除收藏/评分/标签/评论/加入集合等元数据项）并新增对象/OCR/人脸动作，fork 有 `find-person`/`explore-same-folder` 及媒体操作 | 跟随上游精简菜单，元数据操作改由 FileInfo 面板与快捷键承担；保留 fork 特有的 `find-person`/`explore-same-folder` 等条目，接入上游 `RenameFileDialog` 单文件改名；不恢复已退役的批量改名。 |
| 标签 | 上游引入层级标签与 AND/OR 多标签筛选 | 采用上游标签树与筛选；标签分组保持退役。 |
| 主题 | 上游新增稳定主题 ID、自定义主题与多窗口同步 | 采用上游主题实现；保留 fork 内嵌设置不广播守卫（`Settings.vue` 在 `embedded` 时直接返回），各窗口本地应用主题。 |
| 元数据写入 | 上游用 `metadataSync` 跟踪器统一评分/收藏/剔除，删除 fork 的异步写入函数 | 采用上游 `setSelectedMetadata`/`setCurrentMetadata` 跟踪器；在两者恢复 fork 的键盘重复按同一星级取消评分，内容网格 `setSelectedFileRating` 改为上游委托，避免旧路径绕过跟踪器。 |
| 发布流程 | 上游新增 `signing_mode`，手动触发的 `release_tag` 改为可选；fork 有 `workflow_call` 复用链 | `workflow_call` 保留 `release_tag: required: true` 并补 `signing_mode` 默认 `disabled`；`workflow_dispatch` 跟随上游 `required: false`；测试按触发方式分别断言。 |
| 剪贴板 | 上游把 `getClipboardFilePaths` 移入 `common/fileActions.ts`，由 `copyFilesToClipboard` 统一处理 | 采用上游统一复制链；测试改为覆盖 `fileActions` 的路径去重/限额，查看器测试断言转发 RAW 分组配置。 |
| 智能查询 | 上游把智能查询包装改为 async 函数形状 | 保留 fork 的异常传播语义，按上游形状适配。 |
| 构建与依赖 | 上游新增 DNG 预览、SignPath、openssl 升级等 | 接受上游依赖与脚本；`cargo fmt --check` 仅剩既有 `build.rs` 差异。 |

## 保留的本地能力

模型服务与 CUDA 按需运行时、OCR/对象/人脸增量任务、私密区与受管回收、备份恢复、结构化搜索与智能相册（`includeFileIds`/`excludeFileIds`、任意/全部嵌套）、用户标题与访问统计、原生地图 SDK（高德/腾讯）、DLNA、多窗口草稿保护、媒体对话/媒体 AI 搜索、侧栏搜索面板、`scripts/ai-server/` 与 `crates/`。

上游在共同基线存在、后来被 fork 移除的机制（扁平地点分组、批量改名、标签分组、收藏专用工具栏开关）没有因相邻冲突重新启用；收藏筛选并入上游统一的 `browserFilters`/`FilterPanel`。

## 测试适配

- 删除 `src-vite/tests/favoritesFilter.test.mjs`：上游移除 `toggleFavoritesFilter`/`handleFileTypeSelect`/`fileTypeSelectedIndex`，该测试已无法对应任何实现，收藏筛选行为由统一浏览器筛选覆盖。
- `metadataPersistence.test.mjs` 改为覆盖上游 `metadataSync` 跟踪器的 `setSelectedMetadata`/`setCurrentMetadata`，保留失败回滚、重复按星级取消、仅在成功后推进的断言。
- `sidebarCounts`、`offlineCatalog`、`releaseWorkflows`、`fileInfoMetadata`、`imageNavigatorLifecycle`、`viewerInfoPanel` 等测试按上游新增参数、函数形状、菜单顺序与工作流输入更新。
- Rust 侧补齐迁移夹具所需表与列，并为已退役的扁平地点模型删除过时测试；测试仍需串行执行（`--test-threads=1`），并行会触发全局迁移标志干扰。

## 独立审查后的修复

独立只读审查（2026-12-06）确认了三处合并半成品/回归，均已修复并补测：

- 查看器右侧 `FileInfo` 补齐 `tag-states-changed`、`edit-metadata`、`metadata-saved` 接线：内联元数据保存后更新 pane 文件对象并向其他窗口广播；标签增删调用 `syncTagStates`；面板“编辑元数据”按钮复用查看器已有的 `EditMetadataDialog`（`metadataFocus` 改为响应式）。
- 恢复 fork 的查看器作用域释放守卫：`watchPaneFile` 注册 `onCleanup` 使在途 `getFileInfo` 失效，`loadPaneFileInfo` 在写入前检查释放状态，避免组件卸载或作用域停止后回写并重启幻灯片计时器；`viewerInfoPanel.test.ts` 恢复“释放后迟到响应不得写入”断言，并新增查看器内联标签处理测试。
- 从 fork 恢复被上游语言文件遗漏的 4 个 key（`settings.browse.section_album`、`settings.browse.show_subfolder_files_hint`、`settings.browse.folder_sort_hint`、`settings.database.restore_created_at`），覆盖全部 17 种语言。
- 修正本记录中“保留 fork 的菜单内容与顺序”的不准确表述：收藏/评分/标签/评论/加入集合等右键菜单项由上游有意移除，合并结果跟随上游设计，相关操作保留在 FileInfo 面板与快捷键中。

## 验证记录

| 检查 | 结果 |
| --- | --- |
| 前端全量 Node 测试 | 1704 通过，0 失败（`tagFilter.browser.test.mjs` 为上游可选 Playwright 用例，未安装依赖，未计入） |
| 前端生产构建 | 通过 |
| AI runtime wire | 2 通过，0 失败 |
| Rust 全量串行测试 | 1013 通过，0 失败，28 项按条件忽略（`--test-threads=1`） |
| `git diff --check` | 通过 |
| `cargo fmt --check` | 未通过；基线未改动的 `build.rs`、`ai/*`、`metadata/*` 等文件在当前 rustfmt 下已有差异，本轮未做全仓格式重排 |

验证仅使用自动测试与合成夹具；未用真实图库执行删除、恢复或迁移，未调用付费模型，也未完成真实桌面、Linux/macOS、ARM64、真实 GPU、外部模型和电视投放验收。没有推送、发布或修改已有版本标签。
