# SnapPin 截图贴图工具

Windows 桌面截图工具：区域截图、元素选取、贴图置顶、标注与取色、离线 OCR（截图上直接选字复制）、截图翻译。
技术栈 Tauri v2 + Vue 3 + TypeScript，Rust 侧负责抓屏、OCR、翻译与窗口管理。

[![CI](https://github.com/Bai2001/screenshot/actions/workflows/ci.yml/badge.svg)](https://github.com/Bai2001/screenshot/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Bai2001/screenshot)](https://github.com/Bai2001/screenshot/releases/latest)

**[下载安装包](https://github.com/Bai2001/screenshot/releases/latest)** —— `SnapPin_<版本>_x64-setup.exe`，约 10 MB，Windows x64。

## 功能

- **区域截图**：`F1` 触发，所有显示器同时冻结，拖拽选区，显示选区物理尺寸。
- **元素选择**：悬停即高亮指针下的原生控件（UIA 命中，不是窗口猜测）；滚轮上滚退回父级、下滚继续下探，单击直接吸附到控件边界，省得手画。
- **标注**：矩形、椭圆、箭头、画笔、文字、马赛克；撤销 / 重做；6 种预设颜色与 3 档线宽。
- **取色**：遮罩上悬停即出现放大镜与像素色值（HEX / RGB / HSL），`C` 复制色值、`Alt` 循环切换格式。
- **贴图**：选区贴到桌面置顶窗口，可拖动、滚轮缩放（10%–500%）、`Esc` 关闭；`Ctrl+T` 直接贴剪贴板图片（无图时贴最近一次截图）。
- **OCR**：PP-OCRv5 离线识别，识别结果显示为透明文字层，鼠标拖选即可像文本一样选中并 `Ctrl+C` 复制；也可一键复制全部文本。首次识别会自动下载模型（约 21 MB）到 `~/.oar`，之后完全离线。
- **翻译**：OCR 后点「翻译」，默认走 Google 免费接口；也可在设置里切换到任意 OpenAI 兼容接口（baseUrl / apiKey / model）。
- **常驻托盘**：关闭窗口不退出，托盘菜单含截图、贴图、设置、退出；重复启动只会聚焦已有实例。
- **自动更新**：支持每天定时检查、打开设置面板静默检查（最小间隔 30 分钟）与手动检查；发现新版本后在托盘菜单与设置页提示，确认后自动下载校验并重启安装。

## 安装

从 [Releases](https://github.com/Bai2001/screenshot/releases/latest) 下载 `SnapPin_<版本>_x64-setup.exe` 安装即可。

- 系统要求：Windows 10（1803 及以上）或 Windows 11，x64；需要 WebView2 运行时（Windows 11 自带，Windows 10 一般随 Edge 装好，缺失时安装程序会自动下载引导安装）。
- 安装包尚未做代码签名，首次运行会弹 SmartScreen：点「更多信息 → 仍要运行」。
- 安装后常驻托盘，关闭窗口不退出。

## 使用

### 快捷键

| 动作 | 默认热键 |
| --- | --- |
| 区域截图 | `F1` |
| 贴图（剪贴板 / 最近截图） | `Ctrl+T` |

快捷键在设置窗口里可改，格式如 `F1`、`Alt+F1`、`Ctrl+Shift+A`、`PrintScreen`；被其他软件占用时会提示失败并保持原值。

截图上还有两个即时操作：滚轮上滚 / 下滚切换元素层级；`C` 复制指针处的色值（`Alt` 切换 HEX / RGB / HSL）。

### 设置

托盘 → 设置（label `settings`）可配置：

- 截图 / 贴图热键；
- 主题配色、开机自启动与自动检查更新开关（支持手动检查与一键更新）；
- 翻译后端（Google 免费接口 / OpenAI 兼容接口：`baseUrl`、`apiKey`、`model`，`baseUrl` 示例 `https://dashscope.aliyuncs.com/compatible-mode/v1`）；
- 目标语言（简体中文、英语、日语、韩语、法语、德语、俄语）。

配置保存在应用配置目录的 `settings.json`（`tauri-plugin-store`），前端与 Rust 共用同一份。

## 从源码构建

```bash
vp install                 # 安装前端依赖
vp exec tauri dev          # 开发模式（Vite + Rust 热重载）
vp exec tauri build        # 打包 NSIS 安装包
```

需要 Node 24、pnpm 12.23（`package.json` 的 `packageManager` 已钉死，先 `corepack enable` 就能用）、MSVC BuildTools 与 Rust stable（`rustup`）。`vp` 是本仓库首选的封装，`pnpm` 与它等价（`pnpm install` / `pnpm build` 都可用）。OCR 的 ONNX Runtime 由 `oar-ocr` 在构建期自动下载。

## 目录结构

```
src/                   Vue 前端
  views/CaptureOverlay.vue   冻结遮罩 + 选区 + 标注 canvas
  views/PinView.vue          贴图窗口
  views/SettingsView.vue     设置窗口
  components/          工具条、取色放大镜、OCR 文字层、翻译浮层、toast
  lib/                 invoke 封装、标注绘制、几何与取色计算、元素命中链
src-tauri/src/         Rust 后端
  capture.rs          抓屏、冻结遮罩、裁剪与完成截图
  capture/component_pick.rs  UIA 控件命中（元素选择）
  pin.rs              贴图窗口与剪贴板贴图
  ocr.rs              PP-OCR 引擎懒加载与识别
  translate.rs        Google / OpenAI 兼容翻译
  settings.rs         配置读写、设置窗口
  updater.rs          自动更新检查、下载进度与安装重启
  clipboard.rs        剪贴板图片与文本
```

## 开发校验

```bash
vp test                  # 前端几何计算单测
vp run typecheck         # vue-tsc
cd src-tauri && cargo test   # Rust 单测（矩形裁剪、翻译解析）
```

调试构建（`cargo build` / `tauri dev`）会在 `127.0.0.1:9222` 打开 WebView2 调试端口，可用 Chrome DevTools 协议连接各窗口页面排查前端问题；发布构建不带该参数。

## 发布

推一个版本标签即可：GitHub Actions 会在 Windows runner 上打包 NSIS 安装包并生成**草稿** Release，核对产物后手动点 Publish。

```bash
git tag -a v0.1.1 -m "SnapPin 0.1.1"
git push origin v0.1.1
```

版本号三处需一致：`package.json`、`src-tauri/tauri.conf.json`、`src-tauri/Cargo.toml`。也可以在 Actions 页面手动 `Run workflow` 并填入标签名。CI（`.github/workflows/ci.yml`）在每次 push 到 `main` 与所有 PR 上跑前端类型检查/单测/构建与 `cargo clippy`。

发布前需在 GitHub 仓库 `Settings -> Secrets and variables -> Actions` 中配置签名私钥 `TAURI_SIGNING_PRIVATE_KEY`（若生成私钥时设置了密码，同时配置 `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`）；`release.yml` 会自动为 NSIS 安装包签名并上传 `.sig` 与 `latest.json` 到 Release。

## 已知限制

- 一次截图只支持单个显示器内的矩形选区（可跨屏冻结，但不能跨屏拖出选区）。
- 翻译结果以浮层展示，不做逐行贴合原图的对齐。
- OCR 使用行级文本框；框内字符可被浏览器原生选中，但不会切分成独立词组。
