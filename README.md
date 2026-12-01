# HelixNotes

> **Helixnotes中文版（HelixNotes_zh）** — 本仓库是 HelixNotes 的中文分支，基于 v1.3.8，新增繁体中文界面，并修复侧边栏父笔记本笔记数显示为 0 的问题。
> 原作者：**Yuri Karamian**（GitLab [@ArkHost](https://gitlab.com/ArkHost)）｜上游仓库：[gitlab.com/ArkHost/HelixNotes](https://gitlab.com/ArkHost/HelixNotes)｜官网：[helixnotes.com](https://helixnotes.com)｜许可证 AGPL-3.0-or-later。繁体中文采用台湾用语；香港、澳门系统目前共用该词条。
> 本分支已关闭自动更新检查，避免更新回不带中文分支的官方版本；需要更新时请拉取本仓库后重新打包。
> 版本号与上游独立：本分支从 **1.5.0** 起编号（当前 v1.5.1），不跟随上游的 1.3.x。「基于 v1.3.8」指的是分叉自哪个上游版本，不是本分支的版本号。

[![License: AGPL-3.0](https://img.shields.io/badge/License-AGPL--3.0-blue.svg)](https://gitlab.com/ArkHost/HelixNotes/-/blob/main/LICENSE)
[![Latest Release](https://img.shields.io/badge/release-v1.3.8-green)](https://gitlab.com/ArkHost/HelixNotes/-/releases/v1.3.8)
[![Website](https://img.shields.io/badge/web-helixnotes.com-purple)](https://helixnotes.com)
[![Platform](https://img.shields.io/badge/platform-Linux%20%7C%20Windows%20%7C%20macOS%20%7C%20Android-lightgrey)]()

基于 Tauri、SvelteKit 与 Rust 构建的本地 Markdown 笔记应用。

笔记以标准 Markdown 文件的形式保存在你自己的文件系统里。没有云端，也没有格式锁定。

## 关于这个中文分支

一直在找一款趁手的本地 Markdown 笔记本。需求不复杂，但很具体：**可视化编辑**（不想对着源码敲）、**笔记文件夹能随时改**（笔记就是普通文件，放在哪、挪到哪都算数）、**截图粘贴后自动存成图片**。试过的工具里，要么把内容锁进数据库，要么一改目录就断链，要么贴张图还得自己先手动存一遍。

HelixNotes 这几条都满足：Markdown 明文存储、仓库位置随便指、富文本与源码可切换编辑、粘贴图片直接落盘。当时以为它没有中文界面——README 的语言列表里确实一个中文都没写——实际装上才发现上游自带完整的简体中文词条，只是文档没提。既然如此，本分支补的是**繁体中文（台湾用语）**，给习惯繁体的人用。

顺手修掉了一个很影响观感的小毛病：侧边栏里父笔记本的笔记数恒为 0（只统计直属笔记，不含子笔记本），看着像笔记丢了。

这些改动有相当一部分工作由 AI 协助完成：词条翻译、计数逻辑定位、测试核对。

## 下载（上游 v1.3.8 官方发行版）

> 以下发行版由上游官方提供，**不含本分支的繁体中文界面**，版本号也是上游的 v1.3.8。要用中文版，请拉取本仓库后自行打包，或用本分支发布的安装包，见[从源码构建](#从源码构建)。

### Linux

#### Flatpak

从已签名的 ArkHost 仓库安装：

```bash
flatpak install --user https://repo.arkhost.com/flatpak/HelixNotes.flatpakref
flatpak run com.helixnotes.HelixNotes
```

如果系统尚未安装 [Flatpak](https://flatpak.org/setup/)，请先安装。

#### AppImage

AppImage 仅适用于 Fedora 43+、Arch Linux 与 openSUSE Tumbleweed（x86_64）。

[下载 AppImage](https://download.helixnotes.com/releases/v1.3.8/HelixNotes_1.3.8_amd64.AppImage)

#### 各发行版安装包

##### Fedora 43+（DNF）

```bash
sudo dnf config-manager addrepo \
  --from-repofile=https://repo.arkhost.com/helixnotes.repo
sudo dnf install helix-notes
```

##### Debian / Ubuntu / Mint（APT）

```bash
curl -fsSL https://repo.arkhost.com/gpg.key | sudo gpg --dearmor -o /usr/share/keyrings/arkhost.gpg && echo "deb [signed-by=/usr/share/keyrings/arkhost.gpg arch=amd64] https://repo.arkhost.com stable main" | sudo tee /etc/apt/sources.list.d/helixnotes.list && sudo apt update && sudo apt install helix-notes
```

##### Arch / Manjaro（AUR）

```bash
yay -S helixnotes-appimage-bin
```

##### Solus（EOPKG）

```bash
sudo eopkg it helixnotes
```

##### NixOS

<details>
<summary>flake.nix</summary>

```nix
{
  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    helix-notes = {
      url = "git+https://gitlab.com/ArkHost/HelixNotes";
      # inputs.nixpkgs.follows = "nixpkgs";
    }
  };

  outputs = {
    nixpkgs,
    helix-notes,
    ...
  }: let
    system = "x86_64-linux";
    pkgs = nixpkgs.legacyPackages.${system};
  in {
    nixosConfigurations.default = nixpkgs.lib.nixosSystem {
      system = system;
      specialArgs = { inherit helix-notes; };

      modules = [
        /path/to/configuration.nix
      ];
    };
  };
}
```
</details>


<details>
<summary>configuration.nix</summary>

```nix
{
  config,
  lib,
  pkgs,
  helix-notes,
  ...
}:
{
  users.users.<USERNAME> = {
    packages = with pkgs; [
      (helix-notes.packages.${pkgs.stdenv.hostPlatform.system}.default)
    ];
  };
}
```
</details>

#### 手动下载安装包

- [.deb](https://download.helixnotes.com/releases/v1.3.8/HelixNotes_1.3.8_amd64.deb)（Ubuntu 22.04+）
- [.rpm](https://download.helixnotes.com/releases/v1.3.8/HelixNotes-1.3.8-1.x86_64.rpm)

### Windows

[下载安装程序](https://download.helixnotes.com/releases/v1.3.8/HelixNotes_1.3.8_x64-setup.exe)（Windows 10/11）

### macOS（v1.3.6）

macOS 的 1.3.8 版本发布延迟，目前仍提供 1.3.6 版本。

[下载 .dmg（Apple Silicon）](https://download.helixnotes.com/releases/v1.3.6/HelixNotes_1.3.6_aarch64.dmg)（M 系 Mac）

[下载 .dmg（Intel）](https://download.helixnotes.com/releases/v1.3.6/HelixNotes_1.3.6_x64.dmg)

Apple Silicon 版本已由 Apple 签名并公证。Intel 版本仍可能触发 Gatekeeper 警告。如果 macOS 提示 Intel 版本已损坏，请在安装或更新后执行一次：

```bash
xattr -cr /Applications/HelixNotes.app
```

### Android

[下载 APK](https://download.helixnotes.com/releases/v1.3.8/HelixNotes_1.3.8_android.apk)

---

全部版本：[gitlab.com/ArkHost/HelixNotes/-/releases](https://gitlab.com/ArkHost/HelixNotes/-/releases)

## 功能特性

- 带工具栏、斜杠命令、源码模式、代码高亮与查找替换的 Markdown 编辑器
- 并排图片网格，支持图片重排与悬停文字
- **任务视图**：汇总所有笔记中的 `- [ ]` 清单，可设置优先级与截止日期，筛选「今天」或「已逾期」任务，支持列表与日历两种视图（拖动任务即可改期）
- `[[Wiki 链接]]` 与关系图视图
- 全文搜索（Tantivy），针对中文、日文、韩文做了 CJK 适配
- 大纲面板、带日历视图的日记、标签自动补全、拖拽排序
- 实时 KaTeX 公式编辑器（`/math`、`/imath`），弹窗预览，双击编辑
- Mermaid 图表（需手动开启渲染，可复制为 PNG，或另存为 PNG/SVG）
- 加密秘密块（`/secret`），以可移植的 `helix-secret` markdown 代码块存储
- 插入日期/时间（`/date`、`/time`、`/now`），支持 12 小时或 24 小时制；颜色色块（`/color`）；每周起始日可配置
- 笔记本手动排序（可拖到上方、拖入其中或拖到下方）
- 外部 `.md` 查看器模式，支持导入到库
- PDF 预览、Obsidian 导入、「在文件管理器中显示」
- 与富文本、Markdown 源码并列的[可编辑实时预览](docs/live-preview.md)，一个紧凑的编辑模式选择器，以及新建笔记的三按钮偏好
- 桌面端与移动端的[快速切换库](docs/vault-switching.md)，支持保存库路径、添加库与管理库
- AI 写作工具（Ollama / OpenAI 兼容接口 / Anthropic / OpenAI）
- [服务商模型发现与可选的图片输入](docs/ai-models-and-images.md)
- **可选 WebDAV 同步**到你自己的服务器（Nextcloud、ownCloud、NAS）：手动或自动，冲突时保留双方副本
- 版本历史，支持主区域差异对比与只读渲染快照，以及自动备份
- 多窗口、文件关联、专注模式、视图模式
- 主题（浅色、深色与内置配色）、强调色、字体（含内置 Ubuntu 与 Ubuntu Mono）、80–200% 界面缩放
- [日记模板](docs/daily-note-templates.md)，按库导入/编辑 Markdown，支持日期与标题占位符，仅应用于新建笔记
- 界面语言：英语、俄语、荷兰语、德语、西班牙语、法语、意大利语、葡萄牙语（葡萄牙）、葡萄牙语（巴西）、简体中文、日本語，可实时切换；**本分支另补繁体中文（台湾用语）**
- 设置中的[桌面端 MCP 集成](docs/mcp.md)，附带打包好的辅助程序，支持按库只读访问与可选的原生笔记编辑；无需安装 Node.js
- 本地纯文本文件，不经过任何公司云端

### 版本历史

**对比**会把所选快照与编辑器的当前内容（含未保存的修改）进行比较。新增与删除的行会显示恢复该版本后将产生的变化；较长的未改动区段可以展开。

**快照**以只读方式显示已保存的笔记，并提供「查看源码」查看其 Markdown 正文。元数据单独存放，不会被恢复。快照中的链接不可点击，秘密块保持锁定，图表仅在请求时才渲染。

**恢复**会替换当前笔记的正文；如果会覆盖未保存的草稿，则会先请求确认。查看版本不会替换编辑器中的实时内容，也不会重置其撤销历史。

### 笔记信息

从编辑器工具栏打开 **笔记信息**。展开 **Frontmatter** 可查看原始 YAML 头部（含自定义键），此处只能查看、不能编辑。显示的是最近一次加载或保存的元数据，不含未保存的修改；保存后显示会更新。

### 保存笔记

停止编辑三秒后自动保存。持续输入过程中，至少每十秒排队保存一次。Ctrl+S（macOS 为 Cmd+S）、切换笔记与关闭编辑器会立即写出待处理的修改。保存失败时，笔记会标记为 **未保存**，并阻止离开该编辑器。

写盘操作在 UI 线程之外执行，并以原子方式替换文件。未改动的笔记不会被重写。普通保存只更新列表中受影响的笔记、Wiki 链接缓存与任务视图；搜索索引的更新在后台批量进行。外部文件变更仍由文件监视器捕获。

开启 **关闭到托盘** 且托盘图标可用时，关闭主窗口会在保存后隐藏窗口。关闭该设置时，关闭主窗口即退出应用。关闭到托盘设置立即生效；启用托盘图标本身需要重启。显式选择 **退出** 会直接退出，而不是隐藏到托盘。

完整文档：[helixnotes.com/docs](https://helixnotes.com/docs.html)

## 参与翻译

想让 HelixNotes 支持你的语言？复制[英文词条文件](src/lib/i18n/locales/en.json)，翻译其中的值，然后使用 **Translation** 模板把文件附加到 GitLab issue 上。无需构建或编程经验。

占位符、复数形式与提交方式的说明，见[翻译指南与示例文件](docs/translations/README.md)。

## 技术栈

- **前端**：SvelteKit（Svelte 5）+ TailwindCSS v4 + TipTap v3
- **后端**：Rust（Tauri 2.0）+ Tantivy（搜索）+ Notify（文件监视）
- **平台**：Linux（AppImage）、Windows、macOS、Android

## 从源码构建

### 前置依赖

- [Rust](https://rustup.rs/)（1.88+）
- [Node.js](https://nodejs.org/)（22 LTS 或更高版本）
- [pnpm](https://pnpm.io/)
- Tauri 所需的系统依赖：见 [Tauri 前置依赖](https://v2.tauri.app/start/prerequisites/)

### 开发

```bash
pnpm install
pnpm tauri dev
```

### 验证

用一条命令跑完前端检查与测试、MCP 安全/原生 stdio 测试、Rust 测试与 lint，以及生产环境前端构建。原生 MCP 测试还会构建一个 debug 版应用/辅助程序，但不会生成安装包或发布包：

```bash
pnpm verify
```

### 生产构建

```bash
pnpm tauri build
```

## 截图

![编辑器](https://cdn.helixnotes.com/assets/screenshots/screenshot-1.png)
![任务日历](https://cdn.helixnotes.com/assets/screenshots/screenshot-2.png)
![关系图视图](https://cdn.helixnotes.com/assets/screenshots/screenshot-7.png)
![日记](https://cdn.helixnotes.com/assets/screenshots/screenshot-4.png)
![主题](https://cdn.helixnotes.com/assets/screenshots/screenshot-6.png)

## 致谢

HelixNotes 由 **Yuri Karamian** 开发与维护。

- 作者主页：[gitlab.com/ArkHost](https://gitlab.com/ArkHost)
- 上游仓库：[gitlab.com/ArkHost/HelixNotes](https://gitlab.com/ArkHost/HelixNotes)
- 官网与文档：[helixnotes.com](https://helixnotes.com)

本仓库是由原作者作品衍生的非官方中文分支：繁体中文界面与侧边栏笔记本计数修复由本分支维护，其余代码与文档的著作权归原作者及各位贡献者所有，整体仍按 AGPL-3.0-or-later 授权发布。如果这个项目对你有用，建议也给上游项目点个 star，或直接向上游反馈问题。

## 许可证

[AGPL-3.0](https://gitlab.com/ArkHost/HelixNotes/-/blob/main/LICENSE)
