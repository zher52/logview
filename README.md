# 日志查看器

[![CI](https://github.com/zher52/logview/actions/workflows/ci.yml/badge.svg)](https://github.com/zher52/logview/actions/workflows/ci.yml)
[![License: AGPL-3.0-only](https://img.shields.io/badge/license-AGPL--3.0--only-blue.svg)](LICENSE)
[![Release](https://img.shields.io/github/v/release/zher52/logview?sort=semver)](https://github.com/zher52/logview/releases)

**简体中文** · [English](README.en.md)

Rust + GPUI 原生桌面日志查看器(**无 WebView**),交互参考 Chrome DevTools 控制台。

打开本地 / SSH 远端 / HTTP 链接的日志文件,或直接运行命令(`adb logcat`、`journalctl -f`、`docker logs`…)把输出当日志看:正则分析日志级别并着色筛选,支持高亮与过滤检索、实时自动追加(tail -f)、行内链接识别。目标覆盖 macOS / Windows / Linux。

## 界面预览

![主界面](docs/screenshots/main.png)

自动追加(向上滚动自动暂停,回到底部继续;GIF 为实时录制):

![自动追加](docs/screenshots/follow.gif)

## ✨ 功能特性

### 四种日志源

| 类型 | 说明 |
|---|---|
| 本地文件 | stat 轮询 + seek 增量读;自动检测轮换 / 截断并继续跟随 |
| SSH 远端 | SFTP 分块读,支持密码 / 键盘交互 / 私钥文件 / 私钥文本 / 系统 agent / 自动选择;键盘交互在连接时逐项输入且不保存;可经跳板机(ProxyJump,多级)或代理命令连接;同主机多标签共享连接 |
| HTTP URL | `Range` 请求增量拉取,内置 SSRF 防护(见[安全说明](#安全说明));支持 Basic / Bearer / API Key / 自定义请求头认证 |
| 命令 | 本地直接执行或经 SSH 执行;内置 `adb logcat`(全量 / 包名 / 标签)、`tail -F`、`journalctl -f`、`docker logs -f`、`kubectl logs -f` 预设,预设可图形化自定义;进程退出后可退避自动重连,适配设备重连、远端服务重启 |

### 表格视图与列过滤

- 表格视图(默认):表头 + 可拖拽列宽(持久化),时间列显示归一化本地时间,消息列剥离行首时间戳原文不再重复;工具栏一键切换回经典行式(按标签生效);工具栏「列」下拉可按标签逐列显示/隐藏(含来源 / 时间 / 行号等基础列;内存态不落盘,消息列不可关)
- 每列过滤:级别 / 时间 / 来源 / 内容 / 扩展列各列漏斗入口,与工具栏级别 chips、时间过滤、时间线来源开关同一状态,组合过滤互不冲突;扩展列提供可见值清单(含行数)点选过滤
- 扩展列:全局列配置库(提取正则,命名分组 `(?<v>…)` 或首个捕获组),标签页启用、命令预设引用;设置页列开关 = 新标签页默认启用,命令预设里的勾选 = 该预设打开的命令源条件启用(不改全局默认,也不影响文件 / URL 等手动来源);内置预设的列引用可直接在行内调整且升级不回灌,命令预设还可配置「字典映射命令」(如 `adb shell ps -A` 输出 pid→包名),每次打开 / 重连重新求值,logcat 全量输出即可按包名列筛选

### 级别分析与筛选

- 正则级别配置:内置 5 套(通用单词 / logfmt / 方括号 / 方括号单字母 / 单字母),自定义数量不限,按列表顺序判定、首中即停;工具栏下拉即时启停
- 规则支持固定级别或自动映射(捕获组文本 `err→ERROR`、`warning→WARN`、单字母 `d/i/w/e`…);配置可导入 / 导出 JSON、一键恢复内置默认
- 按级别着色:6 级别 + 无级别,暗 / 亮主题各一套可自定义配色;ERROR/FATAL 红色左条 + 底色;工具栏级别 chips 带实时计数,点击开关筛选
- 多行记录聚合与折叠:异常堆栈等无级别续行跟随上一条级别着色与筛选,可按设置自动收起(保留行数可调)

### 检索与智能识别

- 高亮模式(全文可见 + 高亮底色 + 匹配计数 + ▲▼/Enter 跳转)/ 过滤模式(只显示匹配行);关键字与正则、大小写开关
- 行内 ANSI SGR 颜色:基础色 / 亮色 / 256 色 / 24 位真彩色,支持粗体、斜体、下划线、删除线、反显
- 行内 URL 与 POSIX / Windows / 相对路径可点击,新标签页打开(SSH 标签内点击路径继承主机与凭据);整行 JSON 带 `{}` 徽标,pretty 新标签打开

### 多来源时间线

- 本地 / SSH / HTTP / 命令按行内时间戳合并到同一视图,历史与实时均支持;时间格式内置 ISO 8601 / syslog / 访问日志等,可自定义
- 已打开标签右键「聚合到新时间线…」,或 ⌘/Ctrl 多选标签一键合并(接管现有内容,不重新读取来源)
- 来源逐项开关、按时间范围过滤、检索结果按来源分组

### 代码 / 配置文件视图

- 16 种语言语法高亮(基于 syntect):JSON / Rust / Python / JavaScript / TypeScript / Go / C / C++ / Java / Shell / TOML / YAML / Markdown / SQL / Batch / PowerShell
- 工具栏切换「编辑」,`⌘S` 保存并按原编码回写;Markdown 只读态直接渲染预览(标题 / 列表 / 表格 / 代码块,本地图片按文档目录解析)
- 超过 2 MiB 的文件按日志打开;二进制文件不进代码视图

### CSV / TSV 文档视图

- `.csv` / `.tsv` 按表格文档打开:自动探测分隔符(逗号 / 制表符 / 分号 / 竖线,可手动指定)与是否含表头(可选「自动 / 总是 / 从不」,默认「总是」即首行作为表头,可在设置中改),识别 LF / CRLF / 裸 CR 行尾与 UTF-8 BOM;所有打开入口(CLI、拖入窗口、macOS「打开方式」、最近打开、文件选择器、欢迎页)按扩展名路由,时间线里打开 CSV 会新建独立文档标签
- 表格含吸顶表头(每列带漏斗过滤入口,与日志表头一致)、行号列(首行数据从 1 计)、Excel 风格单元格网格线、可拖拽列宽与纵向虚拟滚动,默认只读;每列可配文本 / 正则过滤(表头漏斗弹层宽度与输入框对齐,并回显该列已保存的正则 / 大小写开关),列可隐藏,选中矩形区域复制为 TSV,粘贴自当前单元格起自动扩展行列;状态栏显示总 / 可见行数、列数、选区、分隔符、编码与解析告警,超出行数 / 字节上限时截断并提示
- 开启编辑(`⌘/Ctrl+E`)后可改单元格、增删行列、重命名与移动列,单击单元格即进入编辑并聚焦输入框、`Tab` / `Shift+Tab` 提交并把输入框移到左 / 右相邻单元格、`Enter` / `Shift+Enter` 提交并把输入框移到下 / 上一行(Excel 风格连续编辑),`⌘/Ctrl+Z` 撤销(上限 200 步,同一单元格连续输入合并为一步);表 / 代码分段切换,未修改时代码页显示原文、修改后显示重新序列化的文本
- `⌘/Ctrl+S` 保存:未修改时原样写回原字节,修改后按当前分隔符 / 引号 / 行尾与表头设置序列化并按文件原编码(或指定编码)回写;写同目录临时文件、保留原权限后原子替换,保存前比对 `mtime` 与长度以发现外部修改

### 字符编码

- 日志源自动识别:BOM(UTF-8 / UTF-16LE/BE)→ 严格 UTF-8 直通 → chardetng 猜测(中文优先 GB18030),状态栏显示当前编码
- 识别失效时手动切换:UTF-8 / UTF-16LE/BE / GB18030 / Big5 / Shift_JIS / EUC-JP / EUC-KR / Windows-1252/1251 / KOI8-R;时间线每个来源独立判定与切换

### 大文件与实时跟随

- 虚拟滚动只渲染可见行;大文件初始加载头部 4MB,可「加载全部」或「跳到末尾」(取尾部 2MB,行对齐)
- 粘底跟随,上滚自动暂停并显示「↓ N 条新日志」,回到底部恢复;默认 20 万行上限,超出环形丢弃最旧行
- 命令源输出写本机缓存,暂停 / 回放 / 跳转语义与文件源一致,不丢日志

### 界面与本地化

- 暗 / 亮主题自动跟随系统并实时切换,视觉基于 antd v5 设计令牌;主题色可自定义
- 界面字号 / 日志字号 / 界面字体 / 日志字体均可设置;时间戳列、行号、自动换行可开关
- 中文 / English / Русский 三语界面即时切换
- VS Code 风格设置页:分类导航 + 搜索,改动即时生效并自动保存
- 系统集成:文件管理器「打开方式」与文件关联(`.log/.txt` 等)、拖入窗口打开、CLI `logview 文件...`、最近打开管理
- 「关于」页:版本与构建信息、开源组件清单、检查更新(仅向 GitHub Releases 查询,有新版跳转下载页,不上报本地数据)

### 凭据与安全

- 凭据默认仅本次会话内存;勾选「记住连接」写入系统钥匙串(macOS Keychain / Windows 凭据管理器 / Linux Secret Service),设置文件永不含凭据
- SSH 主机密钥校验:与 `known_hosts` 不一致直接拒绝;未知主机弹窗确认指纹(TOFU)
- HTTP 源强制 SSRF 防护(详见[安全说明](#安全说明))

## 📦 下载安装

预编译产物在 [Releases](https://github.com/zher52/logview/releases):

| 平台 | 产物 | 说明 |
|---|---|---|
| macOS Apple Silicon(M 系列) | `logview-macos-arm64.dmg` | 打开 dmg,把「日志查看器」拖进「应用程序」;同名 `.zip` 为免挂载备用包 |
| macOS Intel | `logview-macos-x86_64.dmg` | 同上,适用于 2020 年及更早的 Intel Mac |
| Windows | `logview-windows-x64.msi` / `logview.exe`(实验性) | msi 每用户安装(开始菜单 +「打开方式」);exe 为单文件便携版,另附 `logview-windows.zip` |
| Linux x86_64 | `logview-linux-x86_64.tar.gz` / `logview-x86_64.AppImage`(实验性) | 便携包含 `.desktop`、图标与 `install.sh`;AppImage 双击即用 |

> 用 `uname -m` 确认架构,M 系列通常为 `arm64`(架构不对会直接打不开,Apple Silicon 跑 x86_64 包需要 Rosetta)。

> 产物是 **ad-hoc 签名、未经公证** 的:macOS 首次打开会被 Gatekeeper 拦下,右键 →「打开」→ 再点「打开」,
> 或到「系统设置 → 隐私与安全性」底部点「仍要打开」;命令行等效:
> `xattr -dr com.apple.quarantine /Applications/日志查看器.app`。
> 可下载 Release 页的 `SHA256SUMS.txt` 执行 `shasum -a 256 -c SHA256SUMS.txt` 核对。

### Linux 桌面集成

```bash
tar -xzf logview-linux-x86_64.tar.gz
cd logview-linux-x86_64
./install.sh                 # 安装到 ~/.local(可 PREFIX=/usr/local 覆盖)
./install.sh --uninstall     # 卸载
```

安装后即可在文件管理器右键 `.log` / `.txt` →「打开方式」中选择「日志查看器」。AppImage 无需安装,`chmod +x` 后直接运行。

### 平台支持

| 平台 | 状态 |
|---|---|
| macOS | 主要开发与验证平台;提供 arm64 与 x86_64 双架构安装包 |
| Windows | CI 构建、msi 打包与静默安装冒烟测试;真机桌面交互未验收 |
| Linux (X11 / Wayland) | CI 构建与打包;桌面环境交互待验证 |

## 🚀 从源码构建

要求 Rust **1.92+**(依赖链 keyring → zbus → oo7 需要 1.92)。首编较慢(gpui / ssh2 / reqwest / keyring),之后增量编译很快。

```bash
git clone https://github.com/zher52/logview && cd logview
cargo run                        # 启动,弹出「打开日志源」对话框
cargo run -- sample/app.log      # CLI 直达打开本地文件
cargo build --release            # 产物 target/release/logview
```

演示自动追加(另开终端,每秒追加一行,`git checkout -- sample/app.log` 还原):

```bash
./sample/gen_log.sh sample/app.log 1
```

开发与打包:

```bash
cargo fmt --all                  # 格式化(CI 检查)
cargo clippy --all-targets --locked
cargo test --locked              # 单元测试 + 打包校验

./scripts/make_app.sh            # (macOS)生成 日志查看器.app 并注册文件类型
./scripts/make_dmg.sh            # (macOS)打成 dmg
./scripts/make_linux.sh          # (Linux)便携包 + .desktop + install.sh,可加 --appimage
pwsh ./scripts/make_msi.ps1      # (Windows,需 WiX 3)产出 msi
```

贡献流程见 [CONTRIBUTING.md](CONTRIBUTING.md),设计文档见 [DESIGN.md](DESIGN.md)。

## 📖 使用指南

### 打开日志源(Ctrl/Cmd+T)

| 类型 | 字段 | 说明 |
|---|---|---|
| 本地 | 文件路径 | 也可点「浏览…」调系统文件对话框 |
| SSH | 主机 / 端口 / 用户名 / 认证方式 / 代理 / 远端路径 | 认证支持密码、键盘交互(连接时实时输入,不保存)、私钥文件、Agent、自动选择;代理支持直连、跳板机、代理命令;远端路径支持可视化浏览(逐层进入,单击文件回填) |
| HTTP | URL / 认证方式 | 需公网地址(见安全说明);跟随依赖服务器支持 `Range` |
| 命令 | 预设 / 参数(本地)或 主机 + 认证 + 预设 / 参数(SSH) | SSH 命令在 SSH 对话框里切「命令」分页 |

「记住连接」勾选后凭据写入操作系统钥匙串,设置文件只保存主机、端口、用户名、路径等非敏感字段;钥匙串不可用时凭据仅本次会话有效。SSH 主机输入框聚焦即展开已保存的服务器列表,也可从系统 ssh 配置批量导入(`HostName` / `Port` / `User` / `ProxyJump` / `ProxyCommand` / `IdentityFile`);旧版明文凭据在启动时自动迁移并清除。

### 命令源

- **预设即数据**:预设保存在 `settings.json` 的 `command_presets`,可在设置页图形化编辑(argv / 执行方式 / 参数字段 / 级别配置关联),不必改代码;参数形如 `["adb", "-s", "${serial}", "logcat", "-v", "threadtime"]`,值为空的参数连同紧邻开关一起丢弃。
- **包名候选**:内置 `logcat 包名` 预设可从设备已安装应用中选择(`pm list packages`,支持过滤与通配),多选时合并为一个时间线标签,每个包一个来源。
- **执行语义**:本地命令按 argv 直接执行,不经 shell;SSH 命令由远端登录 shell 执行,参数逐个单引号转义,可用管道、重定向。
- **命令查找**:本机命令按「设置 → 命令预设 → 命令查找目录」→ 启动环境 `PATH` → 登录 shell `PATH` 的顺序解析为可执行文件;GUI 启动的进程可能拿不到终端里的目录,登录 shell `PATH` 仅在前两层未命中时读取一次(2 秒超时、进程内缓存)。
- **不丢日志**:stderr 合并进同一标签;输出同时写入本机缓存(上限 128MB),暂停 / 「加载全部」/「跳到末尾」与文件源一致;清屏同时清缓存,关闭标签或退出时删除缓存。
- **退出与重连**:标签底部显示退出码;「退出后重试」默认勾选,按退避自动重开(连续快速失败最多 6 次后停),取消勾选则退出后仅保留已有输出;重连前的输出保留在缓存里。
- **认证**:SSH 命令复用 SSH 文件源的认证方式与钥匙串条目,无需重复输入。

### 级别配置

```jsonc
// 设置中的 configs 数组(导入/导出即此格式)
[
  {
    "id": "my-nginx",
    "name": "my-nginx",
    "enabled": true,
    "built_in": false,
    "rules": [
      { "auto": true,  "level": 2, "regex": "(?:^|\\s)severity=(\\w+)", "flags": "i" },
      { "auto": false, "level": 4, "regex": "\\b5\\d\\d\\b",        "flags": "" }
    ]
  }
]
```

- `auto: true` → 取捕获组 1 的文本映射级别(`err/error→ERROR`、`warn/warning→WARN`、`fatal/critical/panic→FATAL`、`trace/verbose→TRACE`、`debug/dbg→DEBUG`、`info/notice→INFO`)
- `auto: false` → 使用固定 `level`(0=TRACE 1=DEBUG 2=INFO 3=WARN 4=ERROR 5=FATAL)
- 多套配置同时启用时按列表顺序判定,**首中即停**;主页工具栏下拉可临时启停

### 检索

| 项 | 说明 |
|---|---|
| 高亮模式 | 全部行可见,匹配处高亮底色(可在「颜色管理」调整);显示匹配计数;`▲`/`▼`/Enter 循环跳转 |
| 过滤模式 | 只显示匹配行(与级别筛选取交集);搜索框显示 `可见/总数` |
| `Aa` | 区分大小写 |
| `.*` | 正则模式(非法正则显示红字提示,不影响现有视图) |

**行选中与复制**:单击日志行选中,Shift/Cmd+点击扩展选区,右键菜单提供「复制整行 / 复制选中 N 行」,Cmd/Ctrl+C 也可复制;链接上的右键菜单额外提供「在新标签页打开 / 在浏览器打开 / 复制链接文本」。

### 快捷键

设置 → 快捷键 里可修改绑定(需带 ⌘/Ctrl 等修饰键,撞键与对方互换),也可恢复默认。

| 键 | 作用 |
|---|---|
| Ctrl/Cmd+T | 打开日志源 |
| Ctrl/Cmd+W | 关闭标签 |
| Ctrl/Cmd+F | 焦点到搜索框 |
| Ctrl/Cmd+K | 清屏(新日志继续追加) |
| Ctrl/Cmd+S | 保存代码视图的修改 |
| Ctrl/Cmd+C | 复制选中的日志行 |
| Ctrl/Cmd+G | 跳转到指定行号 |
| Ctrl/Cmd+, | 打开设置页 |
| Esc | 关闭对话框 |
| Enter(搜索框) | 高亮模式跳到下一处匹配 |

## ⚙️ 配置

设置文件位置:macOS `~/Library/Application Support/logview/settings.json` · Linux `~/.config/logview/settings.json` · Windows `%APPDATA%\logview\settings.json`

保存内容:分析配置与级别配色、字号 / 字体 / 主题色、轮询与加载上限、行数上限、界面语言、快捷键绑定、最近打开、已保存的 SSH 主机、命令预设。全部通过设置页编辑,改动即时生效并自动落盘;凭据只进系统钥匙串,设置文件永不含凭据(见[安全说明](#安全说明))。

## 🔒 安全说明

**SSRF 防护(HTTP 源,强制策略,不可绕过)**

1. 仅允许 `http://` / `https://` 协议,拒绝 URL 内嵌凭据
2. 请求前解析 DNS,对所有解析地址逐个校验,拒绝 localhost、环回、私有与保留网段(IPv4 与 IPv6 全表见 `src/ssrf.rs`)
3. 连接固定到已校验 IP + 原 Host 头,防 DNS rebinding
4. 重定向每一跳重新走完整校验
5. 响应大小有上限

因此**内网 HTTP 日志地址无法访问**;此类场景请使用 SSH 源或本地路径。

**命令源**:本地命令不经过 shell,直接 `exec` 预设里的 argv;SSH 命令交给远端登录 shell 执行,工具只做单引号转义,不做命令白名单——预设由使用者自己维护,运行前请确认命令内容。SSH 代理命令同样由使用者填写并在本机执行,请只使用可信命令。

**凭据**:密码 / 口令 / token 默认仅存于本次会话内存;勾选「记住连接」后由 `keyring` 写入系统钥匙串(服务名 `io.github.zher52.logview`),按 `ssh|用户@主机:端口` / `http|URL` 聚合为一条 JSON,设置文件始终不含凭据。启动时自动迁移旧版明文凭据并立即改写配置文件;钥匙串不可用时退回仅内存 + 手动输入。SSH 私钥正文不写入钥匙串(Windows 单条 2560 字节上限),建议改用私钥文件方式。清理入口:设置「连接 → 已保存的 URL 凭据」逐条删除;删除最近打开的 URL 记录时可同时清除对应凭据。

**SSH 主机密钥**:连接后读取 `~/.ssh/known_hosts` 比对服务器密钥,与已有记录不一致会直接拒绝连接并提示可能的中间人攻击;未知主机会弹窗显示主机、算法与 SHA256 指纹,可选择「仅本次信任」或「信任并记住」。详见 [SECURITY.md](SECURITY.md)。

## 🏗️ 架构

```
UI 主线程(GPUI + gpui-kit;自绘虚拟滚动,只渲染可见行)
   │ crossbeam channel → Cmd { Pause | SeekStart | SeekEnd | Stop }
   ▼                    ← Msg { Append | Replace | Partial | Complete | Truncated | NoFollow | Error }
Tail Worker 线程 × 每标签(轮询 size → 分块增量读)
   ├─ LocalSource  fs::metadata + File::seek/read
   ├─ SshSource    ssh2::Session + SFTP stat/open/seek
   ├─ HttpSource   reqwest blocking + Range(固定已校验 IP,逐跳重定向复检)
   └─ Command      本地 child process / SSH exec(合并 stdout+stderr,退出重试)
```

UI 主线程与每标签一个 worker 只通过两条 channel 通信,不共享锁;模块职责与更多实现细节见 [AGENTS.md](AGENTS.md) 与 [DESIGN.md](DESIGN.md)。

## 🗺️ Roadmap

- [ ] 自动安装更新(需代码签名与 Apple 公证,暂以「检查更新 + 手动下载」代替)
- [x] 降低 macOS 空载内存基线:gpui-kit 1.0(官方 GPUI 0.3)起帧节拍从 `CAMetalDisplayLink` 换为 `CADisplayLink`,drawable 即时呈现、不再提前数帧排队,空载 RSS 从约 200MB 降至约 115MB(gpui-kit#3946 的机制不再适用)

## ❓ FAQ

**界面中文显示异常?** 界面与日志字体可在「设置 → 外观与显示 → 字号与字体」分别指定,留空则跟随系统。若中文显示为方块,说明所选字体不含中文字形:改回「跟随系统」或安装中文字体即可。

**`adb logcat` 没有输出?** 先确认设备连接(`adb devices`)。预设的「设备序列号」留空时由 adb 自行选择;多设备并存请填序列号。找不到可执行文件时,在「设置 → 命令预设 → 命令查找目录」中添加其所在目录,或把预设第一项写成可执行文件的绝对路径。

**命令源的历史保存在哪里?** 每个命令标签会把输出写到系统缓存目录的 `logview/spool/` 下,关闭标签 / 退出应用时删除,清屏时立即清空,异常退出留下的文件在下次启动时清理。缓存上限 128MB,超出后丢弃最早的一半;缓存写入失败时只能实时预览(会有提示)。日志正文会短暂明文落盘,若输出含密钥请及时清屏或关闭标签。

**SSH 打开后报认证失败?** 检查用户名 / 凭据;私钥文件路径指**服务器本地**路径;agent 方式依赖运行环境的 `SSH_AUTH_SOCK`。

**HTTP 打开后提示「不支持跟随」?** 该服务器不接受 `Range` 请求,只能整页查看,无自动追加。

## 🤝 贡献

- 仓库:[github.com/zher52/logview](https://github.com/zher52/logview)(Issue / PR 模板已就位)
- 开发环境、提交规范与 PR 清单:[CONTRIBUTING.md](CONTRIBUTING.md)
- 安全问题请走私密渠道:[SECURITY.md](SECURITY.md)
- 变更记录:[CHANGELOG.md](CHANGELOG.md)

## 📄 许可证

本项目以 [GNU AGPL-3.0](LICENSE) 发布(SPDX:`AGPL-3.0-only`),Copyright (C) 2026 zher52。

- 分发修改版,或以网络服务方式向用户提供本程序时,需按 AGPL 第 13 条向使用者提供完整的对应源代码。
- 内置图标来自 Ionicons(MIT);依赖与素材声明见 [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md)。
- 界面与日志字体从操作系统读取,不再分发字体文件。
