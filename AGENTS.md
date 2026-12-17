# AGENTS.md — 面向 AI 代理的项目说明

本文件供 AI 编码代理与新贡献者快速了解**当前实现**。改动代码前请先阅读；与用户文档冲突时，以 [README](README.md) 与源码为准。

## 项目概述

**日志查看器（Log Viewer / Просмотр журналов）0.11.1**：Rust + GPUI 自绘 UI 的原生桌面日志查看器（**无 WebView**），交互参考 Chrome DevTools 控制台。

- **四种日志源**
  - 本地文件：stat 轮询 + `seek` 增量读
  - SSH 文件：SFTP 分块 `read_at`
  - HTTP(S)：`Range` 增量拉取，内置 SSRF 防护
  - 命令：本机 `spawn` / SSH `exec`，stdout+stderr 合并后先写入本机 spool，再由 worker 补发
- 正则级别分析（内置 + 自定义多配置）、级别着色与筛选、行内 ANSI SGR 颜色、高亮/过滤检索、自动追加（轮换/截断检测）、行内 URL/路径/JSON 识别、代码高亮与 Markdown 预览。
- 表格视图（默认）：表头 + 可拖拽列宽 + 每列过滤（与既有过滤状态同源）；扩展列配置库按提取正则把行文本抽成列，命令预设可配「字典映射命令」（如 pid→包名）在打开/重连时求值。
- CSV/TSV 文档视图：独立于日志视图的文档视图，`.csv` / `.tsv` 按行列模型打开，自动探测分隔符 / 表头 / 行尾，可过滤、编辑（增删行列、重命名 / 移动列）与撤销，保存按原编码回写；细节见「架构要点」第 10 节。
- 许可：**AGPL-3.0-only**（源码头部均有 SPDX 标识）；MSRV **1.92**（`Cargo.toml` 的 `rust-version`）。

### 技术栈

| 层 | 选择 |
|---|---|
| UI | `gpui-kit 1.0`（官方 GPUI 0.3 / gpui-component），组件与主题令牌，locale 跟随界面语言（`zh-CN` / `en` / `ru`） |
| 并发 | 每标签一个 worker 线程；`crossbeam-channel` 传递命令与消息 |
| 网络 | `reqwest` blocking + rustls；`ssh2`（libssh2）blocking |
| 凭据 | `keyring`（macOS / Windows / Linux 原生后端） |
| 其他 | `regex`、`ropey`、`serde/serde_json`、`jiff`(时间处理,1.0 起自 chrono 迁移)、`dirs`、`open`、`syntect`+`two-face`(代码着色)、`encoding_rs`+`chardetng`(字符编码) |

**不要**引入 WebView、tokio 运行时或其他异步栈；保持 blocking + channel 模型。

## 常用命令

```bash
cargo build                      # 调试构建(依赖按 opt-level=2 编译)
cargo run -- sample/app.log      # 打开示例日志
cargo test --locked              # 278 项单元测试 + 1 项源文件行数校验 + 2 项 Linux 打包校验(另有 1 项真实 SSH 联调用例默认忽略)
cargo fmt --all                  # CI 会检查
cargo clippy --all-targets --locked

./sample/gen_log.sh sample/app.log 1   # 演示自动追加(会写入受控的示例文件)
```

- `dev.sh` / `package.sh` 是维护者本机脚本，**不入库**（已在 `.gitignore`）；发布构建用 `scripts/make_app.sh`，支持 `TARGET=aarch64-apple-darwin|x86_64-apple-darwin` 交叉构建（产物固定在 `target/日志查看器.app`），再用 `scripts/make_dmg.sh` 打成 `logview-macos-<arch>.dmg`。Linux 用 `scripts/make_linux.sh`（需在 Linux 上执行，产出 `target/logview-linux-<arch>.tar.gz` 与可选 AppImage；`SKIP_BUILD=1` 可只做打包自检），桌面资源在 `assets/linux/`。Windows 安装包用 `scripts/make_msi.ps1`（需 WiX Toolset 3，源在 `installer/logview.wxs`，产物 `target/logview-<version>-x64.msi`）；`scripts/test_msi.ps1` 在 Windows 上做静默安装/关联/卸载冒烟测试，CI 与 release 的 msi 任务都会跑。
- 运行 `gen_log.sh` 后提交前请还原：`git checkout -- sample/app.log`。
- CI：`.github/workflows/ci.yml`（macOS 阻塞；Windows/Linux 实验性；clippy 暂不阻塞），`audit.yml` 每周依赖审计，`release.yml` 由 `v*` tag 触发。新增逻辑必须配单测。

## 目录结构

```
src/
├── main.rs        入口:解析 CLI argv、创建主窗口与 gpui-kit 主题
├── app_view/      主视图(目录):标签、工具栏、虚拟列表、检索、设置页、打开源对话框、命令对话框、消息轮询
│                  `mod.rs` + 语义化子模块:类型(state/dialog_types/form_types/csv_types 等)、方法与渲染(open_sources/tabs/timeline/settings_*/csv_*/ssh_*/render_*/dlg_* 等,均 ≤600 行)
├── theme.rs       antd v5 令牌(暗/亮)、主题色、字号/行高、系统字体回退
├── assets.rs      内置图标 SVG 表(ionicons 子集),其余回退 gpui-kit
├── ansi.rs        行内 ANSI SGR 解析(剥离控制序列,产出纯文本 + 样式区间)
├── level.rs       Level 常量/别名、LevelConfig/Rule、Engine(正则编译 + 逐行判定)
├── lines/         行模型(目录):`mod.rs` + store(LineStore:字节流→行、级别/时间标注、有序并入、环形丢弃)/time_fmt
├── timestamps/    行内时间戳解析(目录):`mod.rs` + stamper(继承链)/time_util(锚点补齐)
├── search.rs      SearchState + Matcher(文本/正则、大小写、高亮区间)
├── links.rs       URL/POSIX/Windows/相对路径识别、重叠消解、JSON 行探测
├── ssrf.rs        URL 校验与网段表(纯函数,已被单测覆盖)
├── source/        四种日志源(目录):`mod.rs` + open/impls(open/meta/read_at)、http(固定 IP client)、command(SSH 命令执行)、util
├── program.rs     本机命令解析:设置目录 → 启动环境 PATH → 登录 shell PATH(按需采样、超时、进程内缓存)
├── command/       命令预设(目录):`mod.rs` + presets(argv 模板、字段、取值命令)、builtin(内置预设)、suggest、argtext(shell 引用)
├── tail/          worker 协议与两种循环(目录):`mod.rs` + file_worker(文件轮询)、stream(命令流式)、spool(命令源缓存)
├── store/         settings.json 读写(目录):`mod.rs` + persistence/settings_impl(含 configs、ssh_hosts、command_presets、command_path_dirs、旧数据迁移)
├── secrets.rs     系统钥匙串存取(不可用时退回仅内存)
├── ssh_config.rs  解析系统 ssh 配置,导入已保存主机(跳过通配与 Match)
├── session/       SSH 会话层(目录):`mod.rs` + connect/handle/proxy/state(连接复用、空闲关闭、按需重连)、hostkey(主机密钥校验)、util
├── i18n.rs       语义 ID 取词：t/tf/td/tn；译文在 locales/*.toml，由 build.rs 编译期生成查表
├── columns.rs     扩展列：ColumnConfig 持久化模型、内置列定义（logcat PID/TID/Tag/包名）与提取引擎
├── code_input/    正则输入框词法着色(目录):`mod.rs` + tokenize/decorations/shell
├── code/          代码/配置语法高亮(目录):`mod.rs` + syntax(syntect 引擎,16 种语言,PS1 正则兜底)、editor(增量重解析)、markdown/doc_spans/code_block
├── csv/           CSV/TSV 独立文档视图(目录):`mod.rs` + detect(分隔符/表头/行尾探测)、model(行列模型)、edit/undo、io/disk(回写)、filter/query/clipboard
└── encoding.rs    字符编码清单与流式解码(encoding_rs + chardetng;BOM/UTF-8 直通/自动猜测)
```

## 架构要点

### 1. 线程模型

UI 主线程 + 每个标签一个 worker。只通过两条 channel 通信，**不要共享锁**：

- UI→worker：`Cmd { Stop, Pause(bool), SeekStart, SeekEnd, Clear }`
- worker→UI：`Msg { Append{data,offset,size,at}, Replace{…}, Partial{loaded,total}, Complete, Truncated{size}, NoFollow, Error{msg,fatal}, Exited{code,retry_in}, EncodingDetected{name}, HostKeyPrompt(info) }`

文件源走 `worker_file`（轮询 + 增量读，1MB/块、每周期 ≤8MB）；命令源走 `worker_stream`（阻塞读 stdout+stderr 合并流，退出后按 `restart` 退避重连，最多 6 次，`backoff()` 在 `tail/`）。worker 内持有 `StreamDecoder`（`encoding.rs`），Append/Replace 的 `data` 已解码为 UTF-8；`offset/size` 仍按来源原始字节计。

`Cmd` 必须在 ~100ms 内响应（`recv_timeout` + 200ms 读超时），不要把控制循环改成长阻塞。命令源把读线程的字节先追加到 spool，再由控制循环按 4MB/轮的预算补发给 UI；暂停只是停止补发，不丢数据。

### 2. 行模型与视图

- `LineStore::push_bytes` 按 `\n` 切字节再解码，天然 UTF-8 断字安全；默认上限 20 万行，超出环形丢弃。ANSI 控制序列在这里剥离，`Line.ansi` 保存纯文本上的样式区间，检索/链接/复制只处理纯文本。
- 级别在 worker 追加时由 `Engine::eval` 判定；配置变更后由 UI 分帧 `relevel_step`（10 万行/帧）重判定。
- `Tab.view: Vec<u32>`（过滤/隐藏级别的可见行）与 `Tab.matched`（检索命中）在追加时增量维护，条件变化时全量重建。
- 时间线检索结果支持「按来源分组」：工具栏「分组」按钮把当前命中集按 `Line.src` 归组（`Dialog::SearchGroups`），点击行经 `jump_to_line` 定位，不重新匹配。
- 虚拟滚动用 `v_virtual_list` + `VirtualListScrollHandle`；自动换行时 `heights` 缓存行高（宽度变化需失效）。
- 跟随语义：贴底才跟进；上滚自动暂停并累计 `pending_new`；回到底部恢复。“跳至末尾”先 `SeekEnd` 再等 `Replace`，banner 由 `pending_tail_banner` 控制。
- 表格视图（`Tab.table`，默认取设置 `table_view`）：`table_cols()` 是列清单唯一来源（表头/行渲染/`row_sizes` gutter 共用），列宽持久化在 `table_col_widths`；表格模式下消息列按 `Line.ts_end` 剥离行首时间戳原文，ANSI/检索/链接区间经 `project_ranges`/`project_links` 平移进显示坐标系，复制整行仍给原文（选区字节与原文一致，无需映射）；代码/JSON 标签强制经典视图。拖选复制走应用层 Copy action 拦截（根节点 `handle_copy_action`，先于 gpui-kit 基础根的按参与者拼接——否则多行拖选拼出「时间碎片在前、一行散成多行」）：跨多行拖选（`Tab.drag_rows`，行 mouseup 记录，sel_focus 随之扩展）复制完整原始行，行内拖选复制片段，路由收口在 `log_copy_text`（右键「复制选中文本」同路由）；时间列推断段 SelectableText 的 document_order 为行号×2、消息列为×2+1，绕过应用层时参与者拼接仍按行序。
- 列过滤全部收口在 `Tab::passes`（单一可见性谓词）：级别= `Tab.hidden`、时间= `time_from/to`、来源= `member_on`、消息= `Tab.msg_filter`、扩展列= `Tab.col_filters`（值清单在弹层打开时对可见行聚合）；状态均为每标签内存态，不落盘。
- 列显隐（`Tab.hidden_cols`，每标签内存态不落盘）：工具栏「列」下拉（`render_col_vis_menu`）逐列切换，`table_cols()` 内的 `push` 经自由函数 `col_hidden(key, hidden)` 过滤；消息列 key 为 `"message"` 恒不隐藏。折叠列是行内功能图标（`key: None`），不进可选列清单。表头 / 行渲染 / 列宽 gutter 共用同一 `table_cols()`，显隐自动一致。
- 扩展列：`annotate` 在逐行标注时用 `columns::Engine` 提取，结果存 `LineStore.field_spans`（与 `lines` 平行的 span 表，drain/retain_src/clear 全操作同步）；配置变更走 `reconcile_cols` → `relevel` 分帧重提取（`relevel_range` 同帧重算级别+提取）；字典列渲染时查 `Tab.dictionary`（键 `(行来源, 列 id)`，worker 经 `Msg::Map` 上报）。
- 消息列剥离时间戳需**同时**满足「表格视图 + 时间列在显示 + 该行有行内时间戳」（`AppView::message_offset`）：只剥离不显示会让时间从界面彻底消失。改这里的判定务必连带更新该函数与 `message_offset_requires_table_and_visible_time_column`。
- 内置扩展列（`columns::builtin_configs`，`columns.rs`）随设置载入按 `columns::restore_builtin` 补回（按 id 判重，不覆盖用户改动），默认 `enabled: false`，由命令预设的 `column_config_ids` 选中后才随标签启用；设置页扩展列区的「恢复内置列」按钮（`reset_builtin_columns`）复用同一函数，误删后无需重启即可补回。内置预设升级新增的字段由 `store::backfill_builtin_preset_fields` 补进老配置（仅在用户没自定义过、即 `column_config_ids` 为空**且 `columns_customized` 未置位**时填），否则新能力对老用户不生效。内置预设的 argv/字段仍只读（`preset_begin_edit` 对 builtin 直接返回），但其列引用可在行内直接编辑（`preset_builtin_toggle_column`，即时写回并置 `columns_customized`）；自定义预设保存时（`preset_save`）同样置位，防止用户主动清空的选择在升级时被回灌。删除扩展列（`remove_column`）经 `command::strip_column_ref` 从所有预设剔除该 id 引用并置位；有引用时先经 `del_column` 进入行内二次确认（`SettingsPanel::col_del_confirm`）。

### 3. 命令源（0.3.0）

- 设置页「命令预设」是图形化编辑器:名称、argv、执行方式、字段(`PresetField`)、取值命令(`ResolveSpec`)、`level_config_id` 都可维护;保存时校验字段 key 唯一。`command/` 是**纯数据 + 展开**：`CommandPreset { id, name, local, ssh, argv, fields, resolve, level_config_id, builtin }`；`plan()` 校验必填字段、展开 `${key}`，`resolve` 用于打开前取值（输出第一个词，如 adb PID），每次打开/重连都重新求值。
- 持久化只存 `preset id + values + restart + raw`（`SourceParams::Command`），不存当次 PID。
- `MapSpec { key, argv }` 是字典映射命令：预设声明目标扩展列 id 与本机/SSH 短命令，`source::open_command` 在主命令就绪后逐条执行（capture_local/capture_ssh，失败跳过该条），结果经 `Msg::Map` 上报、UI 合并进 `Tab.dictionary`；argv 来自用户预设、不经 shell，凭据约束与命令源一致。内置 `logcat 全部` 预设已配 `ps -A -o PID,NAME` 的 pid→进程名映射（包名列）；映射输出按「每行前两个 token」解析（`parse_map_output`），故 `ps` 必须用 `-o PID,NAME` 之类的两列格式。
- `source::open_command`：本地先经 `program::resolve` 按「设置 `command_path_dirs` → 进程 PATH → 登录 shell PATH」解析为绝对路径，再 `Command::new(argv[0]).args(…)`（**不经过 shell**）；登录 shell 仅在前两层未命中时采样一次（`$SHELL -lic env`，2 秒超时，进程内缓存，失败按空处理）。SSH 走登录 shell，非 `raw` 时逐项单引号转义，`raw` 允许管道/重定向。新增本机执行入口必须复用该解析，不要直接 `Command::new(裸名)`。
- 本地 stdout/stderr 由独立读线程汇入同一 channel；Windows 使用 `CREATE_NO_WINDOW` 避免黑框。
- 命令源有本机 spool（`dirs::cache_dir()/logview/spool/`，单文件上限 128MB，0600）：`SeekStart` 从缓存开头回放，`SeekEnd` 取缓存尾部，`Clear` 截断缓存；暂停期间继续落盘、恢复后补发。缓存关闭标签/退出时删除，异常退出残留在启动时清理（超过 24h）。缓存不可写时退化为直通模式并在 UI 提示。

### 4. 配置与持久化

- 路径：`dirs::config_dir()/logview/settings.json`。
- `settings_rev` 是配置变更的驱动信号：变更后各标签重编译 `Engine` 并按需重判定，同时防抖落盘。
- 标签页的启用配置是 `Tab.enabled_ids`；设置里的 `configs[].enabled` 只是新标签页默认值。
- `command_presets` 与内置预设按 id 合并（升级后新增内置项自动补齐）。
- `command_path_dirs` 是本机命令的附加查找目录：加载时去空白去重，启动与设置变更时同步给 `program` 模块。

### 5. HTTP 与 SSRF

`ssrf::validate_url` 校验协议、拒绝 URL 内嵌凭据与 localhost/.local，解析 DNS 后对**全部**地址校验，连接固定到首个合法 IP（防 rebinding），重定向每一跳重新校验并重建 client。网段表见 `ssrf.rs`，已有单测覆盖。

### 6. 凭据与 SSH

- 密码/口令/token/私钥正文默认仅在内存；勾选「记住连接」后写入系统钥匙串（服务名 `io.github.zher52.logview`，与包标识一致），设置文件永远不含凭据，`SourceParams::sanitized()` 用于最近打开。
- 旧版明文凭据在加载时迁移，迁移失败也要清除明文。
- SSH 连接握手后比对 `~/.ssh/known_hosts`：**密钥不一致直接拒绝**；未知主机弹出指纹确认（TOFU），可选仅本次信任或写入 `known_hosts`。
- 会话复用走 `session::acquire`：同一「用户@主机:端口 + 凭据摘要」只建一条连接，多标签共享；最后一句柄释放后保留 30 秒，由清扫线程断开。共享会话工作在非阻塞模式，SFTP 与命令通道遇 `EAGAIN` 重试；连接失效后下一次操作按需重连，代次（`next_generation`）递增以忽略旧通道的迟到错误。
- 认证统一走 `session::authenticate`：密码被拒时自动用同一口令重试 keyboard-interactive；`SshAuth::Auto` 依次尝试 ssh-agent 与 `~/.ssh/id_*`（跳板机默认用它）。键盘交互（`SshAuth::KeyboardInteractive("")`）不保存口令：连接时经 `ConnAsk::auth` 回调把 `AuthPromptInfo` 送到 UI，逐项输入后回传，仅本次会话内存缓存供复连；不要写入钥匙串。需要新增认证方式时同时更新 `sanitized()`/`has_secret()`/`scrub_auth()` 与钥匙串映射（`Secret`）。
- 连接代理由 `SshProxy` 描述：`Jump{spec,hosts}` 优先用结构化列表逐跳握手，旧数据回退到 `spec` 的 `[user@]host[:port]` 文本；`Command{command}` 在本地执行并以 stdin/stdout 作传输；两者都通过本地回环 TCP 对把「非 socket」传输接给 libssh2，跳板机泵线程单线程非阻塞轮询，避免并发使用同一会话。每跳可单独配置认证方式与「记住」，凭据只进系统钥匙串（`Secret::from_auth`），连接时按需取回。代理命令框用 `code_input::shell_decorations` 做轻量 shell 着色（命令名 / 选项 / 变量 / 引号 / 注释 / 重定向），只负责颜色，不改编辑行为。代理配置参与会话复用键，改动后旧连接不会被误复用。

### 7. UI 与主题

- 全部自绘：`theme.rs` 提供 antd v5 语义令牌（暗/亮两套 `Palette`）、自定义主题色、字号（9–24pt）与行高。
- 字体从系统读取（不打包字体），中文按系统字体栈回退；`mono_family()` 供日志区。
- 新增界面元素一律用 `theme::...` 访问器与缩放字号，不要硬编码颜色/字号。
- 打开入口：CLI argv、拖入窗口（`ExternalPaths`）、macOS Finder「打开方式」、命令对话框（SSH 对话框内「文件 | 命令」分页 / 欢迎页「命令」）。

### 8. 代码视图

`code/` 用 syntect 引擎（two-face 文法包，纯 Rust fancy-regex 后端）做语法高亮：支持 16 种语言（JSON/Rust/Python/JS/TS/Go/C/C++/Java/Shell/TOML/YAML/Markdown/SQL/Batch/PowerShell）；`ParseState` 跨行推进保证块注释/多行字符串正确延续，着色按 scope 归入五类映射主题令牌；JSON/YAML/TOML 键名以轻量前瞻识别补齐（syntect 文法不区分键值），PowerShell 文法被 fancy-regex 后端排除、用正则做行级兜底。只读视图走整份预计算（`DocSpans`，与 store 行一一对应），编辑器走 `CodeHighlighter`（编辑后增量重解析，状态收敛复用旧缓存）。`MAX_CODE_BYTES = 2 MiB`（超出按日志打开）、`MAX_PREVIEW_BYTES = 512 KiB`（Markdown 预览上限）；Markdown 的本地图片按文档目录解析，缺失时显示提示。打开代码文件先做编码检测（`encoding.rs`）与二进制守卫（控制字符占比过高不进代码视图），保存按原编码回写。

### 8.1 字符编码

`encoding.rs` 的 `StreamDecoder` 在 worker 侧把各来源原始字节流式解码为 UTF-8：自动识别顺序 BOM（UTF-8/UTF-16LE/BE）→ 严格 UTF-8（直通零转换）→ chardetng（≤4KiB 小样本先做零替换结构校验，兜底 GB18030 优先）；采样上限 16 KiB，不足时 worker 在首载完成/流结束调 `finish_sampling` 收口。切换编码 = 重建该源 worker 从头加载（`Msg::EncodingDetected` 上报判定结果给状态栏）；时间线成员各自持有解码器互不影响，成员切换会 `retain_src` 抽掉旧行等新数据并入。命令流 spool 自解码后均为 UTF-8，暂停/回放语义不变。

### 9. 时间线合并（多来源）

- 入口：标签栏「时间线」按钮（`AppView::add_timeline_tab`）；空时间线显示添加引导，已有来源时显示来源条。SSH / URL / 命令对话框与文件选择器在时间线页里提交会调 `open_in_tab` → `add_timeline_member`，拖入窗口的文件也追加到当前时间线。已打开的标签还能右键「聚合到新时间线…」（`open_aggregate_dialog`，勾选列表）或 ⌘/Ctrl+点击标签多选后点工具栏「聚合」（`aggregate_tabs`）：接管各标签的行数据、worker 通道与继承链（`LineStore::take_partial` 转交残行、`adopt_block` 重映射 `src`），不重新读取来源，聚合后原标签关闭。
- 每个来源保留自己的 worker、`LineSplitter`（残行）、`Stamper`（时间继承链）与 `prev_level`（级别继承链）；`parse_member_block` 负责切分与标注，合并只发生在 `LineStore::insert_block`。
- 排序键 `(Line.ts, Line.src)`，分隔行恒排末尾。尾部追加走增量维护；迟到行插到中间会返回插入点 < 原长度，调用方必须全量重建 `matched/view` 并清空折叠组、行高缓存与选区。
- `Line.ts` 与 `Line.est`：原文时间优先；识别不到时继承同源上一条（`est = true`），再不行用锚点兜底。过滤与排序用 `ts`，展示优先原文时间、否则接收时间。
- 时间过滤区间存在 `Tab.time_from/time_to`，由 `Tab::passes` 参与可见行判定；输入解析在 `timestamps::parse_bound`。

### 10. CSV/TSV 文档视图

- `csv/`（SPDX AGPL-3.0-only）是 CSV/TSV 独立文档视图的解析与编辑模型，与日志视图完全独立：数据是自己的行列模型（稳定 `RowId` / `ColumnId`），不经过 `LineStore`，保证 `rows[].cells.len() == columns.len()` 恒成立。
- 探测：分隔符在逗号 / 制表符 / 分号 / 竖线间按前 ~50 行的字段数一致性打分（`.tsv` 偏好制表符），可手动覆盖；表头自动判定（首行非空、互不相同且与数据行存在类型差异），可「总是 / 从不」覆盖；识别 LF / CRLF / 裸 CR 行尾与 UTF-8 BOM。
- 解析走 `csv` crate（`flexible(true)`、`has_headers(false)`、显式分隔符与引号），覆盖引号字段、`""` 转义、字段内换行 / 分隔符、空行、参差行、行尾空字段、单列 / 空文件 / 仅表头等形态；`visible_rows` 把显示行映射回源行，过滤 / 编辑 / 复制始终命中正确的源记录。
- 编辑命令 `CsvEdit::{Cell, InsertRows, DeleteRows, InsertColumn, DeleteColumn, RenameColumn, MoveColumn}`，撤销 / 重做栈上限 200 步，同一单元格的连续击键合并为一步；每列过滤 `ColumnFilter { text, regex, case_sensitive }` 按 AND 组合（空 = 不筛），列可隐藏（仍保留在模型与写回文件中），列宽按列独立；矩形选区复制为 TSV，TSV 粘贴锚定当前单元格并把行列数自动扩展到超出当前边界的位置。
- 保存：模型未修改时原样写回打开时的原始字节（字节级一致）；修改后按当前分隔符 / 引号 / 行尾与表头设置序列化，按文件探测或用户选定的编码回写（`encoding::first_unencodable` 用于定位无法表示的字符并中止），先写同目录临时文件、复制原文件权限，再原子替换（Unix `rename`，Windows 删除后重命名回退）；保存前比对 `mtime` 与长度以发现外部修改。单测在 `csv/tests.rs` 内，样本在 `tests/fixtures/`（`gen_large_csv.sh` 供本机生成大文件，说明见 `tests/fixtures/README.md`）。
- 数值列：`CsvDoc::numeric_columns()` 逐列采样最多 200 个非空单元格，数字占比 ≥ 80% 即算数值列（全空列不算；`is_numeric` 先 `trim`），结果按列下标缓存在 `CsvUi.numeric`（与行尺寸 `sizes` 同批计算、同批失效）；渲染时单元格与列头一起右对齐（`TextAlign::Right`），单元格文本用代码视图的数字配色 `pal.code_num`（暗色浅绿 / 亮色绿色）与文本列的 `pal.text1` 区分。
- `app_view/`：`DocView { Log, Code, Csv }` 与 `Tab::is_log() / is_code() / is_csv()`，原先用 `code.is_none()` 推断「日志」的分支改走这些谓词；`DocKind { Log, Code(Lang), Csv }` + `kind_for_path(path)` 统一判定文档类型，`.csv` / `.tsv`（大小写不敏感）进 CSV 视图，其余回退既有代码语言识别，未识别仍按日志打开。标签页构造统一收口在自由函数 `document_tab_for_path`（先 `Tab::try_csv_tab` 再 `Tab::try_code_tab`，都返回 None 才按日志打开），`open_source`（CLI argv / 拖入窗口 / macOS「打开方式」/ 日志内链接 / 最近打开 / 各对话框都走它）与 `open_in_tab`（占用当前空白标签页）都必须经该函数——新增打开入口或文档类型时只改这里，不要再直接调 `try_csv_tab` / `try_code_tab`（漏调会让 CSV 掉回日志视图，`csv_paths_route_to_csv_document_tab` 钉住该路由原语）。
- 时间线标签里打开或拖入 CSV 会新建独立 CSV 标签（不加入时间线），聚合标签列表只列日志标签；`Tab::try_csv_tab()` 读文件（经 `StreamDecoder` 解码原始字节，带二进制内容守卫），`Tab::csv_file()` 构造文档标签，CSV 标签不启动 tail worker。
- CSV 视图有独立工具栏（类型徽标 `CSV`/`TSV`、只读 / 编辑开关、表格 / 代码分段切换、分隔符下拉、表头开关、列显隐清单、撤销、重做、保存、清除过滤）、独立状态栏（总 / 可见行数、列数、选区、分隔符、编码、解析告警数、截断提示）与独立表格网格（吸顶表头、行号列、可拖拽列宽、横向滚动、`v_virtual_list` 纵向虚拟滚动、默认只读）；超出行数 / 字节上限时截断并转只读。状态栏编码菜单新增 CSV 分支：重读文件并按所选编码重建模型。
- 代码页在表格未修改时显示原文、修改后显示重新序列化的文本；从代码切回表格会解析编辑缓冲并替换模型（解析失败则留在代码页），面板切换按表头名恢复列顺序 / 隐藏列 / 过滤。新快捷键：`⌘/Ctrl+E` 切换编辑模式、`⌘/Ctrl+S` 保存、`⌘/Ctrl+Z` / `Shift+⌘/Ctrl+Z` 撤销 / 重做表格编辑、`⌘/Ctrl+F` 聚焦当前列过滤、`Tab` / `Shift+Tab` 在单元格间移动、`Enter` 进入编辑或提交、`Esc` 取消。
- - 只读表格的交互:方向键在可见行列间移动(Shift 扩展选区)、`⌘/Ctrl+A` 全选、直接键入即以该字符进入编辑、双击或 Enter 进入编辑,Enter 提交后下移到下一个可见单元格、Tab 提交并右移、Esc 取消;字段内含换行的单元格不换行时行内只显示首行并加 `⏎` 标记、悬停提示显示完整内容;开启「自动换行」后整段原文按列宽折行渲染(内嵌换行逐行展开),行高由 `estimate_row_height` 预估——它按 `\n` 计行,与渲染共用 `csv_cell_text_width`(列宽减去内边距与分隔线),两边口径必须一致。右键菜单提供复制单元格 / 本行 / 本列、行列增删、重命名、左移 / 右移该列。列重排走右键「左移 / 右移该列」(未实现拖拽表头换序)。含 `\n` / `\r` / `\t` 的单元格改用多行输入框就地编辑(`CsvEditor::Multi`,由 `csv_cell_needs_textarea` 判定):单行输入框会被 GPUI 归一化删掉这些字符,所以这类单元格必须走 `TextareaState`——Enter 提交并下移、Shift+Enter 格内换行、Tab / Shift+Tab 连续编辑、Esc 取消、失焦提交;编辑期间该行行高临时按「单元格行数 × 行高」放大(`csv_edit_row_height`,退出编辑靠 `sizes` 失效复原),在单行 / 多行单元格之间移动时重建输入框,旧框的 Blur 事件用 `entity_id` 守卫以免重复提交;提交时若与原值的差异只是被删掉的换行 / 制表符,按未修改处理并保留原值(`csv_edit_commit_value`,三条提交路径共用)。列头含这些字符时仍拒绝就地重命名,只给状态栏提示。
- `.csv` / `.tsv` 的扩展名即是视图承诺:`Tab::try_csv_tab` 只在文件读不出来(`metadata` / `read` 失败)时返回 `None` 交给日志路径报打开错误;读到字节但解码不完整或疑似二进制时按 UTF-8 lossy 打开,并往 `CsvDoc.issues` 塞一条 `CsvIssueKind::Open(原因)`,由 `render_csv_notice` 的告警条显示(可关闭)。绝不允许 `.csv`/`.tsv` 静默降级成日志视图——`every_csv_fixture_routes_to_csv_view` / `degraded_csv_still_opens_in_csv_view` 钉住这条。
- CSV 的渲染态在 `AppView.csv_ui`(`HashMap<tab id, CsvUi>`)里惰性建立,唯一必经入口是 `render_csv_pane` 顶部的 `csv_ui_mut(tab)`;漏掉它首帧就会渲染成空白网格(连表头都没有),新增 CSV 渲染入口时必须保证该状态已建立。
- 关闭有未保存修改的 CSV 标签会先弹「保存并关闭 / 放弃修改 / 取消」;`mtime` / 长度变化时保存会弹「覆盖 / 重新加载 / 取消」。CSV 文件在打开时一次性读取解析(未做分批加载线程),超过行数 / 字节上限即截断为只读并在状态栏提示。
`store/` 新增 `CsvSettings`（`Settings.csv`，字段均 `#[serde(default)]`）：`delimiter`（`"auto"` / `comma` / `tab` / `semicolon` / `pipe`）、`header`（`"auto"` / `"always"` / `"never"`）、`font_size`、`wrap`（默认关）、`show_row_numbers`（默认开）、`max_rows`（默认 `csv::DEFAULT_MAX_ROWS` = 200000）、`max_mb`（默认 64）；设置页新增「CSV/TSV」分组与「恢复默认」，三语同步。`main.rs` 声明 `mod csv;`。

## 硬性安全约束（不得弱化）

1. HTTP 源只允许 `http/https`，保持 DNS 全地址校验 + 固定 IP + 逐跳重定向复检。
2. 凭据只进钥匙串或内存，任何情况下不得明文落盘；新增字段先过 `sanitized()`。
3. 命令源不设命令白名单：预设由用户维护，UI 不得自动执行未展示给用户的命令；SSH 命令保持单引号转义（`raw` 模式除外，需明示风险）。
4. SSH 主机密钥不一致必须拒绝连接。
5. 修改 `ssrf.rs` / `source/` 的请求或执行路径时，在 PR 中说明安全影响。

## 代码约定

- 错误：面向用户的消息用可读 `String`（中文为源文案，带插值时用 `i18n::tf`），可操作；worker 通过 `Msg::Error` 上报。
- 注释：模块顶部 `//!` 一句话职责；非直观逻辑写中文行内注释。
- 命名：类型/文件与职责对应；UI 以中文为源文案，经 `i18n` 词典切换英文，协议字段英文。
- 依赖：新增依赖需说明理由；UI 层锁定 `gpui-kit 1.0`（1.0 起默认后端为官方 `gpui =0.3.0`，Kit 自身 API 遵循 semver，GPUI 升级只发生在 minor 版本；devtools 依赖 `gpui-devtools 0.8`，同样基于官方 gpui）。
- 许可：新增源文件头部加
  ```rust
  // SPDX-License-Identifier: AGPL-3.0-only
  // Copyright (C) 2026 zher52
  ```
- 文件体积：`src/` 下单个 `.rs` 文件理想 ≤300 行、硬上限 600 行；超过硬上限视为不合规，按职责拆分为子模块目录。`tests/file_size.rs` 会在 `cargo test` 中扫描 `src/` 并列出超限文件。
- 提交前：`cargo fmt --all`、`cargo build`、`cargo test --locked`。
- i18n：文案用语义 ID（如 `i18n::t("common.cancel")`），译文只改 `locales/{zh,en,ru}.toml`，`build.rs` 校验三语键一致后才生成查表；带插值用 `i18n::tf("id", args)`，计数用 `i18n::tn(n, "status.rows")`（英文 one、俄语 one/few），运行时消息与历史数据（预设名、配置名）用 `i18n::td(&text)` 按中文原文反查。新增文案必须同时补三份 TOML，`cargo test` 会校验源码里的 ID 是否存在。

## 已知限制（勿当 bug 修）

- macOS 空载内存基线约 115MB（gpui-kit 1.0 / 官方 GPUI 0.3 实测；gpui-pre 时代约 200MB）。旧基线来自 `CAMetalDisplayLink` 帧同步驻留 3–4 张窗口大小的 IOSurface（上游 gpui-kit#3946）；官方 GPUI 0.3 已换 `CADisplayLink`（只做帧节拍，drawable 即时呈现），该机制不再适用，issue 针对的 gpui-fast 后端另有修复（v0.1.20 起同样弃用 CAMetalDisplayLink）。
- HTTP 服务不支持 `Range` 时只能整页查看，无法自动追加（发送 `NoFollow`）。
- 内网/环回 HTTP 地址被 SSRF 策略拒绝，属有意行为。
- 命令源历史受 spool 上限（128MB）约束；超出后只保留最近一半，更早的内容请用命令参数获取（`journalctl -n`、`docker logs --tail`）。
- SSH 未知主机采用 TOFU 确认（仅在无法读取 `known_hosts` 时静默放行，见 `SECURITY.md`）。
- Windows / Linux 的界面交互未在真机充分验证；Linux 的文件关联依赖 `assets/linux/logview.desktop` 与 `install.sh`（装到 `$PREFIX`），AppImage 由 `AppRun` 启动；Windows msi 为每用户安装并写入 `HKCU\Software\Classes` 的「打开方式」注册，CI 会做静默安装/关联/卸载冒烟测试，真机桌面交互仍未验收。
- 界面支持中文 / English / Русский 切换（设置 → 界面语言）；工具栏、对话框、设置页、状态栏、命令预设与常见错误提示均已覆盖，未收录词条依次回退英文、中文。

## Git 约定

- 提交信息中文：`<类型>: <一句话摘要>` + 空行 + 要点；类型 `feat/fix/refactor/docs/chore/perf/test`。
- `Cargo.lock` 入库；`target/`、`.DS_Store`、`.mimosa/`、`dev.sh`、`package.sh` 已忽略。
- 版本号唯一来源是 `Cargo.toml`；构建提交由 `build.rs` 用 `git rev-parse --short=8 HEAD` 注入 `GIT_HASH`（无 `.git` 时为 `unknown`），「关于」页展示并提供复制；`README` 与 `CHANGELOG` 需随功能同步。
---

## 调试约定（gpui-devtools）

本项目可选集成 gpui-devtools 0.8，仅在带 `devtools` feature 的开发构建中可用。

### 启用方式

- 构建：`cargo run --features devtools`
- 快捷键：macOS `cmd-alt-i`，其他平台 `ctrl-alt-i`
- release 构建不包含检查器，这是预期行为，不要在 release 构建中尝试打开检查器。

### 使用原则

1. **先定位，后修改。** 遇到 UI 布局或样式问题时，先用元素选择器选中目标元素，查看其源码位置、元素 ID、bounds、margin/border/padding，再决定改哪段代码。
2. **以源码位置为准。** 检查器给出的源码位置比肉眼推断更可靠；如果检查器显示的位置与预期不符，以检查器为准。
3. **键盘问题看 Keyboard 标签。** 如果涉及快捷键或 focus 行为，使用检查器的 Keyboard 标签查看 key context 栈、可用 action 及其绑定、最近击键触发的 action。GPUI 不暴露“哪个元素持有 focus”，面板只告诉你“有东西被 focus”，不要依赖它做精确断言。
4. **检查器不替代测试。** 检查器用于人工诊断和定位问题；自动化验证仍然通过 `cargo test` 或应用内的测试基础设施完成，不要试图让 AI 通过检查器“驱动” UI 来做回归测试。
5. **不要为使用检查器而引入额外依赖。** 如果某个问题在没有检查器的情况下也能通过日志和测试定位，优先用现有手段。

### 失败处理

- 如果 `cargo run --features devtools` 编译失败，先检查 `cargo tree -i gpui` 是否唯一（gpui-kit 1.0 精确锁定官方 gpui 0.3.0，本地依赖不得引入第二套 gpui），以及 Rust 版本是否 >= 1.98。
- 如果检查器面板不出现，确认是否传入了 `--features devtools`，并确认初始化代码确实位于 `app.run` 闭包内且未被条件编译排除。
- 不要在 release 构建中调试检查器；release 不包含它是设计目标，不是 bug。
