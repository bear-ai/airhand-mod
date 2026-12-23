# airhand魔改版

基于 [sqlpxc/airhand](https://github.com/sqlpxc/airhand) 的独立修改版。桌面客户端支持 Windows x64 和 Apple Silicon Mac，网页控制端可自行部署。

[下载最新版本](https://github.com/bear-ai/airhand-mod/releases/latest) · [全部版本](https://github.com/bear-ai/airhand-mod/releases) · [上游中文说明](README.zh-CN.md)
[2.6.4 · 线路诊断、中继管理与 Cloudflare 用量配置](docs/turn.zh-CN.md)


## 下载

| 平台 | 安装包 | 签名 |
| --- | --- | --- |
| Windows x64 | [下载 2.6.4 EXE](https://github.com/bear-ai/airhand-mod/releases/download/v2.6.4/Airhand_2.6.4_windows-x64-setup.exe) | 未签名 |
| macOS Apple Silicon | [下载 2.6.4 DMG](https://github.com/bear-ai/airhand-mod/releases/download/v2.6.4/Airhand_2.6.4_macos-arm64.dmg) | 应用使用项目固定自签名证书，不含个人证书，未经 Apple 公证，Gatekeeper 可能拦截 |

Windows 被控端普通 AV1 支持硬件优先、libaom 软件回退，按可用 CPU 核心数限制软件编码分辨率和帧率。Mac 保留启动白屏修复，首次更换签名可能需重新授权。可在对应版本的 Releases 页面获取 SHA256SUMS.txt 校验。旧版未配置本仓库更新源，请先手动安装一次。2.4.1 起客户端从本仓库检查更新，发现新版本时由用户选择是否安装。

## 网页控制端多用户管理与 RIV 解码

以下功能随当前网页源码提供。使用旧版网页压缩包时，请按[从源码构建](#从源码构建)重新构建网页端。桌面客户端无需为此重装。

### 启用多用户管理

1. 在导出的网页项目中，将 `web/.env.example` 复制为 `web/.env`。已有配置请直接编辑，保留原来的服务器和证书设置。
2. 在 `.env` 中设置 `AIRHAND_WEB_USERS=/data/users.db`，并为 `AIRHAND_WEB_PASSWORD` 设置独立的高强度初始密码。在 `web` 目录执行 `docker compose up -d --build`。
3. 通过 HTTPS 打开控制台，用 `airhand` 和初始密码登录。进入「设置 → 账号与密码」，也可直接访问站点下的 `/account`。首次登录后建议修改密码。

管理员可创建普通用户、重置密码、禁用、启用和删除账号。普通用户可修改自己的密码。新密码至少 12 个字符。修改或重置密码、禁用或删除账号会断开该账号的所有网页会话。登录有效期为 12 小时。

管理员沿用原网页端的设备配对身份。普通用户分别配对，同名账号删除后重建也需要重新配对。网页账号密码与远端设备的配对码相互独立。

- 数据库初始化后，修改环境变量不会重置管理员密码。未设置 `AIRHAND_WEB_USERS` 时沿用旧版单密码模式，两项均留空会允许匿名访问。
- Compose 将数据库和配对身份保存在宿主机 `web/data/`。请限制访问并妥善备份，不要提交该目录、数据库、证书私钥或 `.env`。直接运行二进制时请指定静态文件目录之外的持久化路径。

### 使用 RIV 混合无损解码

网页构建会包含经过校验的 RIV WebAssembly 解码器。连接支持 RIV 编码的被控端后，在「画质 → 编码格式」选择 RIV。若选项为灰色，请先刷新页面，检查「本机解码」和「对方编码」是否都列出 RIV。若本机缺少 RIV，检查网页部署是否包含 `assets/riv_web-*.wasm`，以及浏览器能否加载该文件。

## Mac 2.5.5 更新后重启

从 2.5.5 更新到后续版本时，更新器会等待旧进程退出，延迟 1 秒后启动新版。新版确认主窗口可见后，更新器会再检查进程是否稳定运行 2 秒。如果启动失败或窗口确认超时，按 1、2、4 秒的间隔最多重试三次。若旧进程约 60 秒后仍未退出，更新器会记录超时并停止，不会强制结束旧进程。

在访达按 ⇧⌘G，输入 `~/Library/Logs/Airhand/update.log` 查看本机重启日志。`window_confirmed` 表示窗口已显示且进程仍在运行，并不表示远程连接已恢复。`restart_failed` 表示四次尝试均未成功，请手动打开「应用程序」里的 Airhand。

从 2.5.4 升到 2.5.5 的重启仍由 2.5.4 执行，只有新版已启动时才会写入应用侧日志。

## Mac 启动行为

手动打开或自动更新后重新启动时，Airhand 会显示主窗口。通过 macOS 登录项或 `--background` 启动时，只在菜单栏运行。已在后台运行时，再次打开应用可调出主窗口。

## Mac 2.5.3 起的 RIV 混合无损模式

先升级被控 Mac 并重新连接，在控制端的「画质与带宽」中选「RIV」。Mac 直接采集 BGRA 画面，减少彩色小字的色度损失。动态区域在双方支持时优先使用 VideoToolbox HEVC，其次为 AV1 或 H.264。没有共同的视频格式时只传无损桌面。

为兼容现有控制端，5K 横屏在 RIV 模式下最高传输 3840×2160。无损指采集缩放后的静态桌面。需要 5120×2880 原始像素时，请选普通视频编码并将分辨率上限设为「原始」。

## Mac 升级后如何重新授权

如果系统设置里 Airhand 的开关已打开，应用仍提示缺少录屏或辅助功能权限，旧授权可能对应之前的签名。**没有权限提示就无需重置。** 本机使用同一张证书从 2.5.2 覆盖升级到测试版时，两项权限都保留了。

先确认新版已放入“应用程序”，再按 **⌘ Q** 完全退出 Airhand。退出会断开远控，请在这台 Mac 上操作。

### 方法一：在系统设置中重新添加

打开“系统设置 → 隐私与安全性”，只处理提示缺失的权限。

1. **录屏与系统录音**（部分系统叫“屏幕录制”）。选中 Airhand，点「−」移除旧记录，再点「+」添加 `/Applications/Airhand.app` 并打开开关。请选择录屏分区，避开“仅系统录音”。
2. **辅助功能**。同样移除旧记录，重新添加上述应用并开启。若系统显示“系统与 App 保护覆盖”，仅在信任该应用且需要远程操作整台 Mac 时选择“覆盖系统保护”。这会允许 Airhand 控制键鼠和其他应用，可能访问所有数据。按系统提示在本机确认。

选择应用时，可按 **⇧ ⌘ G** 输入上述路径，避免选到 DMG 里的副本。

### 方法二：用终端清除旧记录

如果旧记录无法移除，在“终端”中按需执行对应命令。第一行重置录屏，第二行重置辅助功能。

```bash
tccutil reset ScreenCapture app.airhand.client
tccutil reset Accessibility app.airhand.client
```

命令只清除 Airhand 对应的授权记录，不会自动授予权限。重新打开 Airhand，按提示进入系统设置并允许所需权限。

**验证**　完成任一方法后，完全退出并重新打开 Airhand，确认首页不再提示缺少权限。可从另一台设备连接，检查能否看到桌面并操作键鼠。

## 2.5 混合无损增强版

基于 [上游 v0.5.7](https://github.com/sqlpxc/airhand/releases/tag/v0.5.7)。在画质面板中选择 RIV，可让桌面优先使用无损传输，运动区域按双方能力使用 AV1、H.265 或 H.264。无共同视频格式时可以仅传无损画面，快速运动可能增加带宽占用。

RIV 要求两端支持新版协议。Mac 从 2.5.3 起也可作为 RIV 被控端，Windows 和 Linux 继续支持。设备在线状态依赖中转端支持。发行包默认直连 GitHub 更新。

## 功能

- Windows 保留虚拟屏、画面增强及 H.265 内置软解 R2。Mac 支持 Metal 显示、VideoToolbox 硬解、H.265 软解回退和 AV1 软件编码。
- 网页控制端可添加、编辑、删除服务器，设置默认服务器或恢复预设。新部署默认连接 `39.105.40.56:4433`。可用 `AIRHAND_SERVER` 与 `AIRHAND_SERVER_FP` 指定自己的中转服务器和证书指纹。
- 画质面板按两端的编解码能力提供选项。建议先用 1080p、30 FPS 观察流畅度。
- [浏览器解码检测工具](tools/decoder/) 可在该目录运行 `python3 -m http.server 8000 --bind 127.0.0.1`，打开 http://127.0.0.1:8000/HEVC-check.html 。

## 从源码构建

根目录以 Windows R2 为基础，`variants/` 存放 macOS 和网页端的差异文件。请在仓库根目录用 Python 3.9 或更高版本导出目标平台到全新的目录。导出不会改动仓库。

```sh
python3 tools/prepare.py windows ../airhand-windows
python3 tools/prepare.py macos ../airhand-macos
python3 tools/prepare.py web ../airhand-web
```

- **Windows** 在 x64 开发者命令行里按 [构建说明](docs/building.zh-CN.md) 准备 Rust、Node.js、MSVC、CMake 和 NASM。把 Release 附带的 x265 源码解压到环境变量 `W` 所指的目录，运行 [Windows 依赖构建脚本](tools/windows-deps.cmd)，再到导出目录的 client 下执行 `npm ci` 和 `npm run tauri build`。修改内置 HEVC 解码器后用 `python vendor/hevc/embed.py` 重新生成模块。
- **macOS** 在导出的 macOS 目录内安装构建依赖及 Xcode，在 client 目录运行 `npm ci` 和 `npm run tauri build -- -b app`。自 2.5.2 起，维护者在仓库根目录使用 `tools/sign-airhand-macos.sh <Airhand.app路径>` 完成固定自签名。该步骤依赖本机钥匙串，不适用于第三方构建。
- **Web** 在导出的 web 版本目录运行 `cd web`，复制 `.env.example` 为 `.env`，设置独立的 `AIRHAND_WEB_PASSWORD` 后执行 `docker compose up -d --build`。公网访问请配置 HTTPS。编辑附加中转时，后端会验证地址和指纹。
- **发布** 桌面端默认从 `bear-ai/airhand-mod` 检查更新。可通过 `AIRHAND_UPDATE_REPO` 覆盖，显式置空可关闭。版本标签用 `vX.Y.Z`，文件名用 `Airhand_X.Y.Z_windows-x64-setup.exe` 和 `Airhand_X.Y.Z_macos-arm64.dmg`。移动端提供源码，本次未发布移动安装包。

## 许可

保留上游 [MIT 许可](LICENSE)。各第三方组件适用各自的许可，包括 [x265](client/src-tauri/licenses/x265.txt)、[libaom](client/src-tauri/licenses/libaom.txt)、[HEVC 解码器](client/public/hevc-LICENSE.txt) 和 [虚拟显示器驱动](client/src-tauri/windows/vdd/LICENSE.txt)。Windows 包链接 x265，其源代码随发布提供。
