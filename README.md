# PhotonLogin (photon-login-tauri)

面向 **PICO Space Pro** 等独立 VR 头显的跨平台桌面端（Windows / macOS）登录同步工具，基于 **Tauri v2** 构建。

通过内嵌 WebView 完成官方网页登录并自动拦截回调/会话，一键经内置 ADB 写入头显端 `com.interdime.photon` 私有存储，**零手动复制 URL、无需配置 ADB/Python/Node 环境、凭据不落盘**。

## 核心特性

- **内嵌 WebView 三通道自动捕获**
  - **Meta OAuth 回调模式（默认）**：自动拦截 `/auth/android/complete` 回调参数并在后端完成会话换取。
  - **Photon 官网兜底模式**：自动监听 `photon-xr.com` 登录后的 `localStorage` / `sessionStorage` 及登录响应 JSON。
  - **自定义入口 URL**：支持自定义任意登录页地址测试回调捕获。
- **内置 ADB，开箱即用**
  - 发行版已打包官方 Android Platform-Tools（macOS `adb` / Windows `adb.exe` + DLL，Windows 端静默执行无黑框），用户无需单独安装 SDK。
- **凭据安全隔离**
  - 不向远端登录页暴露 Tauri IPC 权限；
  - 捕获到的会话仅驻留本机进程内存，界面与日志自动脱敏，绝不写入本机磁盘。
- **跨平台自动发布**
  - 内置 GitHub Actions 流水线（[release.yml](.github/workflows/release.yml)），推 tag 自动产出 Windows（`.exe` / `.msi`）与 macOS（Apple Silicon / Intel `.dmg`）。

## 下载与使用

前往右侧 **Releases** 页面下载对应系统的安装包：
- **Windows**：`PhotonLogin_*_x64-setup.exe`（推荐）或 `.msi`
- **macOS (Apple Silicon)**：`PhotonLogin_*_aarch64.dmg`
- **macOS (Intel)**：`PhotonLogin_*_x64.dmg`

### 使用步骤
1. 在 PICO 头显中开启「开发者模式 → USB 调试」并连接电脑（在头显内点击允许 USB 调试）。
2. 确保头显已安装开启 `debuggable` 的 Photon 适配版 APK（如经 `PSPPort` 转换）。
3. 打开 **PhotonLogin**，确认设备列表已识别 PICO 头显，点击 **「打开内嵌登录窗口」** 完成登录即可自动捕获并同步到头显。

> **首次打开提示**：
> - **macOS**：如提示无法验证开发者，右键 App 选择「打开」，或在终端运行一次 `xattr -cr /Applications/PhotonLogin.app`。
> - **Windows**：SmartScreen 提示时点击「更多信息 → 仍要运行」。

## 本地开发与打包

### 依赖
- Rust（stable）
- Node.js 20+（使用 `tauri build` 打包时需要）

### 本地编译 macOS DMG
```bash
bash scripts/build_macos_dmg.sh
```

### 触发 GitHub Actions 双端发版
```bash
git tag v0.1.0 && git push origin v0.1.0
```
或直接在 GitHub 仓库的 **Actions → Release Windows & macOS Installers → Run workflow** 手动触发。
