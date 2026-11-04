# Windows 安装包

在 Windows x64 上从干净源码生成离线安装包，需要 Rust stable、带 `rc.exe` 的 Windows SDK 和 NSIS 3.11。在仓库根目录运行：

```powershell
.\scripts\build_installer.ps1
```

如果工具未加入 PATH，可显式指定 cargo.exe 和 makensis.exe：

```powershell
.\scripts\build_installer.ps1 -CargoPath "$env:USERPROFILE\.cargo\bin\cargo.exe" -NsisPath "C:\Program Files (x86)\NSIS\makensis.exe"
```

脚本会读取 Cargo.toml 版本、编译程序、准备 dist\rust-xmind.exe，并在仓库上一级目录生成安装包及 SHA-256 文件。随后可运行 `./scripts/package.ps1` 生成源码和便携版归档。

中文界面，当前用户安装，无需管理员权限。安装向导会询问是否创建桌面快捷方式（默认勾选），开始菜单快捷方式和系统卸载入口会自动创建，不抢占 .xmind 默认打开方式。默认目录：%LOCALAPPDATA%\Programs\RustXMind。卸载只删除明确的程序文件，保留用户导图及自动暂存。

/PORTABLE 是可选的免注册表解包模式。安装包未使用商业代码签名证书签名。
