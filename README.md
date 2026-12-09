# RustXmind

一个为本地 XMind 8 文件打造的 Rust 原生桌面编辑器。浅色画布、彩色分支、中文界面，运行时不连接网络，不需要账户。

## 直接使用

双击 **dist/rust-xmind.exe**。这是 Windows x64 原生程序，带有 RustXmind 图标，无需安装开发环境。依赖 Windows 自带字体和图形驱动。可把 .xmind 文件拖入窗口，或拖到 exe 上打开；也可以在 Windows“打开方式”中选择此程序。

安装向导提供“创建桌面快捷方式”选项，默认勾选；开始菜单快捷方式会自动创建。便携模式不创建快捷方式。

打开后，左侧会自动扫描桌面和 OneDrive 桌面中的 `.xmind` 文件，包含最多 8 层子目录、最多显示 200 份。也可以用“打开文件”或拖入窗口导入 `.md`、`.markdown` 和 `.opml` 大纲；导入后另存为 `.xmind`。程序不会把个人导图打包进软件。

## 已实现

- XMind 8 单画布 ZIP/XML 文件读写；新建导图；文件损坏和新格式文件的明确错误提示。
- 新增、删除子树、多行编辑、根主题编辑、拖拽改父级和调整顺序。
- 向右自动布局、中文自动换行、嵌入图片、概要括线、外框显示。
- 可将 PNG、JPG、GIF、BMP 图片拖到主题上插入，按原格式内嵌保存；多张图片一次拖入会一起添加，也可撤销。
- 画布上按 Ctrl+V 可将系统剪贴板截图新建为带图的子主题，与粘贴文字行为一致；新主题标题留空，按 F2 命名，图片内嵌保存并支持撤销、重做和 PNG 导出。
- 画布上粘贴普通文字时自动创建子主题；多行文字按行批量创建子主题，空行会忽略。
- 分支折叠、全体展开、按标题查找与批量替换、搜索定位、画布/大纲视图切换、平移缩放、适应窗口。
- 100 步撤销/重做；节点右键菜单与 Ctrl+C/X/V 支持整分支复制、剪切、粘贴，也可跨已打开导图粘贴并保留内嵌图片。
- 覆盖保存前自动备份原文件到同目录的 `RustXmind Backups` 文件夹，每份导图保留最近 10 份；备份失败时停止覆盖。
- 自动记住最近打开的文件、画布缩放和折叠状态，下次启动时恢复。
- 节点右键菜单包含编辑、新建子级/同级、分支操作、折叠和删除。
- 保存/另存为；未保存关闭、打开和新建保护。
- 2 秒自动暂存，启动时发现异常退出的恢复文件；恢复为新文件以保护原文件。
- Markdown 大纲、FreeMind .mm、无水印整图 PNG；PNG 导出时展开全部分支。支持导入 Markdown 列表/标题和 OPML 大纲（UTF-8、UTF-16、GB18030 编码）；导入内容会作为未保存的新导图打开，原文件不会被覆盖。

## 快捷键

|操作|快捷键|
|---|---|
|子主题 / 同级主题|Tab / Enter|
|编辑 / 完成编辑|F2 或双击 / Ctrl+Enter|
|编辑框换行 / 取消|Enter / Esc|
|删除子树|Delete|
|复制 / 剪切 / 粘贴分支、文字或截图|Ctrl+C / Ctrl+X / Ctrl+V|
|同级上移 / 下移|Alt+↑ / Alt+↓|
|折叠 / 展开当前分支|Space 或节点右侧圆钮|
|撤销 / 重做|Ctrl+Z / Ctrl+Y（或 Ctrl+Shift+Z）|
|保存 / 另存为|Ctrl+S / Ctrl+Shift+S|
|新建 / 打开|Ctrl+N / Ctrl+O|
|搜索 / 适应窗口|Ctrl+F / Ctrl+0|
|缩放|画布上滚轮或 Ctrl+滚轮；Ctrl+加号 / Ctrl+减号|
|平移|拖动画布空白处|

拖拽放到目标节点中央，将其设为子主题；放到目标节点上、下四分之一区域，插入到它的前、后。

## 文件与恢复策略

格式内核保留原 ZIP 中除 content.xml 外的所有条目及其字节，包括图片、样式、修订和缩略图。XML 保留未知元素、命名空间、属性和注释。更新后的 XML 排版、实体表达方式可能不同，但语义保持一致。旧缩略图不重新生成，第三方工具的文件预览可能暂时仍显示旧图。

保存先在目标文件夹内写入临时文件、验证、同步，再原子替换。覆盖已有导图前，程序将原文件备份到同目录的 `RustXmind Backups` 文件夹，每份导图保留最近 10 份；备份失败时会停止保存。任何写入失败均提示错误。

自动暂存位置：%LOCALAPPDATA%/RustXMind/session-*/autosave.xmind。恢复文件可能包含个人信息，只保存在本机。可用 RUSTXMIND_DATA_DIR 环境变量指定其他位置。若多份历史暂存存在，启动先提示最新的一份；已恢复的旧暂存会保留作为备份，可在确认另存后手动删除。

概要与外框按节点 ID 维护覆盖成员。删除部分成员会缩小范围，前方插入会移动范围。XMind 8 的范围必须连续，因此会拒绝把覆盖成员拆成不连续的顺序，以及移走全部覆盖成员的操作，并保留编辑前状态。

## 范围边界

本版本按用户的 Rust 要求交付原生 exe，替代原需求文档中的单 HTML 交付形态。未实现 P2：XMind 2020+ JSON 格式、其他布局、富文本、新增/删除概要外框、HTML 导出。导出 .mm 与 Markdown 为树形大纲，不复制 XMind 专有样式、图片和分组视觉效果；PNG 和 .xmind 保留所需视觉元素。

当前仅支持单 sheet、向右逻辑图。运行时没有网络请求代码、账户或云服务。编译依赖首次获取可能需要联网，最终用户运行 exe 不需要联网。

## 开发与测试

需要 Rust stable（已使用 rustc 1.90.0、Windows MSVC 构建）和 Windows SDK 的 `rc.exe`，用于把应用图标嵌入程序。生成安装包还需要 NSIS 3.11。

    cargo run --release
    cargo test
    cargo build --release
    cargo run --release --bin verify -- "C:/Users/你的用户名/Desktop" "C:/Temp/RustXmind-verify-run" "docs/verify-files.local.tsv"

验收清单使用 `path<TAB>nodes<TAB>depth` 格式，真实文件名只放在本地的 `docs/verify-files.local.tsv` 中；该文件已加入忽略列表，不提交。verify 只读取清单内的文件，并把往返文件、导出文件和报告写到一个新的空目录。原始目录与输出目录不能相同或互相包含。文件格式解析、往返验收和导出均由 Rust 程序完成。

打包源码、便携版和离线安装包可在 Windows PowerShell 中运行 `./scripts/package.ps1`。该脚本读取 Cargo.toml 的版本号，并要求先生成 `dist/rust-xmind.exe`、安装包及其 SHA-256 校验文件。也可通过 `-OutputPath` 指定 ZIP 输出位置。

模块：src/xml.rs（XML 保真）、src/document.rs（格式与编辑）、src/import.rs（Markdown/OPML 导入）、src/layout.rs（布局与文字度量）、src/export.rs（导出）、src/app.rs（桌面交互）。Cargo.lock 锁定依赖版本。GUI 与文件内核解耦。

详情见 docs/验收报告.md。依赖清单见 Cargo.toml；界面使用 [egui/eframe](https://github.com/emilk/egui)。
