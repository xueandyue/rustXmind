# Windows 安装包

在 Windows x64 上从干净源码生成离线安装包，需要 Rust stable、带 `rc.exe` 的 Windows SDK、NSIS 3.11 和 Windows 自带的 .NET Framework 4.x（含 Framework64 的 csc.exe）。在仓库根目录运行：

```powershell
.\scripts\build_installer.ps1
```

如果工具未加入 PATH，可显式指定 cargo.exe 和 makensis.exe：

```powershell
.\scripts\build_installer.ps1 -CargoPath "$env:USERPROFILE\.cargo\bin\cargo.exe" -NsisPath "C:\Program Files (x86)\NSIS\makensis.exe"
```

脚本会读取 Cargo.toml 版本、编译程序、准备 dist\rust-xmind.exe，并在仓库上一级目录生成安装包及 SHA-256 文件。也可用 `-OutputDirectory .\release` 将两者写入调用目录下的 release 文件夹。若后续需要运行 `./scripts/package.ps1`，请使用默认输出目录。

脚本使用同一份临时主程序构建安装包，成功后依次发布主程序、辅助程序、安装包、校验文件和构建记录。若替换失败，脚本会按相反顺序恢复旧文件。若恢复遇到占用，请保留警告中列出的临时目录，核对备份后再发布。

`dist/release.sha256` 记录本次主程序和安装包的 SHA-256。运行 `scripts/package.ps1` 时，脚本会核对实际写入 ZIP 的两个文件与这份记录是否一致。旧构建缺少记录或两者不匹配时，请重新运行 `scripts/build_installer.ps1` 后再打包。

中文界面，当前用户安装，无需管理员权限。安装向导会询问是否创建桌面快捷方式（默认勾选），开始菜单快捷方式和系统卸载入口会自动创建，不抢占 .xmind 默认打开方式。默认目录：%LOCALAPPDATA%\Programs\RustXMind。卸载只删除明确的程序文件，保留用户导图及自动暂存。

安装包和便携 ZIP 使用 installer/package 下的中英文离线说明。卸载时仅清理归属记录中由安装器创建且仍为空的文档目录。旧 v3 记录缺少目录信息时会保留这些目录。开始菜单中的 RustXmind 子目录若为目录联接，安装器会跳过该目录中的快捷方式并保留联接。

若安装目录中有普通文件占用 .rustxmind-rollback 或 .rustxmind-cleanup，操作会在写入前停止。请先核对文件来源并将个人文件移到安全位置。若 .rustxmind-cleanup 已存在且为空，安装器会保留它，在 .rustxmind-rollback 中按完成记录清理备份。中断后仍可使用 /CLEANUP 重试。

安装器将说明和许可文件放在安装目录的 RustXmind-docs 子目录。卸载后即使该目录或其 vendor 子目录中仍有个人文件，也可以原路径重装。安装器保留无关文件，遇到同名目标冲突或链接目录时会在写入前退出。升级没有归属标记的旧版时，请先备份个人文件，另选新目录或先卸载旧版。请勿手动删除 RustXmind-docs 中的 .owner 文件，卸载程序会检查该标记。

主程序是必选组件。安装器内嵌的辅助程序使用 .NET Framework 4.x，无需用户另装编译器。安装成功时才写入 v3 归属记录，逐个记录受管文件及快捷方式的 SHA-256。升级、卸载前会重新校验。v1 和 v2 记录不能证明内容一致，请使用原版本卸载器或改选空目录。不要手工补写归属记录。

普通安装会在应用和卸载注册表项中写入 RustXmindOwner，绑定安装目录、归属记录和版本。安装、升级和卸载都会在更改程序文件前核对注册表。路径大小写差异可以接受，命令参数必须完全一致。若受管值有冲突或缺少可信归属标记，请从可信备份恢复原注册信息后重试，勿手工补写标记。旧版若未提供注册表标记，请使用原版卸载器。卸载只移除受管值，保留其他设置。

桌面与开始菜单快捷方式可自行删除或修改。升级时按当前安装选项补建缺失的快捷方式。升级和卸载都会保留只读或用户修改过的快捷方式。核心程序及文档仍需通过完整的内容校验。

升级和卸载会先备份受管文件，记录受影响的注册表值和类型。出现错误时会尝试恢复这些值、快捷方式和原文件。恢复目标与备份内容冲突时，保留现有文件和 .rustxmind-rollback 中的原件，退出码为 3。请先将两者复制到安全位置并核对。断电或进程被强制终止后，请保留未完成的备份供手动恢复。

退出码 4 表示操作已提交但备份清理未完成，5 表示清理被阻止或操作已回滚但仍需清理。关闭占用文件的程序后，可使用原安装包单独重试清理。下例中的 /D 必须在最后，路径无需引号。

```powershell
.\RustXmind-0.2.0-Setup-x64.exe /S /CLEANUP /D=C:\Apps\RustXmind
```

仅有完成记录且内容校验通过的备份可清理。若原文件为只读，请先确认文件归属，再自行恢复可写状态并重试。清理程序只会解除已验证备份副本及完成记录的只读属性，不更改原文件属性。清理不会继续未完成的安装，也不会删除恢复冲突中的备份。请勿直接清空 .rustxmind-rollback 或 .rustxmind-cleanup。

源码包要求校验文件仅含一行 SHA-256、两个空格和准确的安装包文件名。脚本会回读临时 ZIP 并逐项核对内容，全部通过后才替换原包。

便携 ZIP 使用同目录临时文件构建。只有完整解压校验通过后才会替换同名包。可在生成 dist/rust-xmind.exe 后运行 `./scripts/build_portable.ps1 -OutputDirectory ./release`。

/PORTABLE 是可选的免注册表解包模式。安装包未使用商业代码签名证书签名。
