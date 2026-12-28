# PicKin

PicKin 用于查找安装包、压缩包和源文件中的**重复图片和相似图片**。它可以识别完全相同的文件、同一张图的不同尺寸和编码版本，也能找出换色、加角标或局部修改过的相似图片，供人工复核。

你可以在本地打开 HTML 报告，逐张对比图片和文件路径，也可以在 CI 中只检查本次变更新增的问题。工具只生成报告，不会删除或修改输入文件。

## 下载与运行

在 [GitHub Releases](https://github.com/zhouzhouyou/pickin/releases) 选择与电脑匹配的压缩包。解压后即可运行，无需安装 Rust。仓库为私有时，需要先登录有访问权限的 GitHub 账号。

| 系统 | 处理器 | 下载文件 |
|---|---|---|
| macOS | Apple 芯片 | `pickin-vX.Y.Z-macos-arm64.tar.gz` |
| macOS | Intel | `pickin-vX.Y.Z-macos-x64.tar.gz` |
| Linux | x86-64 | `pickin-vX.Y.Z-linux-x64.tar.gz` |
| Windows | x64 | `pickin-vX.Y.Z-windows-x64.zip` |

在解压目录打开终端，运行以下命令。将 `app.apk` 换成要扫描的文件或目录，完成后打开 `review.html`。

```sh
# macOS / Linux
./pickin scan app.apk -o review.html
```

```powershell
# Windows PowerShell
.\pickin.exe scan app.apk -o review.html
```

每个版本附带 `SHA256SUMS`，可用 `shasum -a 256`、`sha256sum` 或 PowerShell 的 `Get-FileHash` 核对下载文件。将可执行文件所在目录加入 PATH 后，可直接使用下文的 `pickin` 命令。Python CI 驱动仅依赖标准库。

## 产物扫描

检查已经打包的 APK、AAB、IPA、ZIP 或解包目录。可用 `pickin diff` 对比两次构建的报告。[支持的格式、跨包查重和构建增量检查](docs/artifacts.md)

## 源码扫描

在打包前运行 `pickin scan . -o report.json --html review.html`。目录扫描自动遵循 Git 工作区的 `.gitignore`。可按需选择平台预设、自定义同名资源规则，并与分支共同祖先的报告做增量比较。[目录规则、平台预设和 CI 示例](docs/source.md)

## 从源码构建

安装 Rust stable 和 Cargo，在仓库根目录构建并扫描一个安装包。

**macOS 和 Linux**

```sh
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
pickin scan app.apk -o report.json --html review.html
```

**Windows PowerShell**

```powershell
cargo build --release --locked
$env:Path = "$PWD\target\release;$env:Path"
pickin.exe scan app.apk -o report.json --html review.html
```

打开 `review.html` 查看图片和路径。没有安装包时，将 `app.apk` 换成 `examples/images` 即可。报告内嵌预览，可离线打开，请按原产物的保密级别处理。

## 按场景选择预设

**目前没有自动图片分类。** 一次扫描中的所有图片共用一套匹配设置。工具不会先判断图片是图标、照片还是漫画，再自动切换策略。混合资源包可以先按默认设置扫描，再按目录分别复核。

```sh
pickin -c presets/icons.toml scan app.apk -o icons.html
pickin -c presets/comics.toml scan pages/ -o pages.html
```

| 场景 | 建议配置 | 复核时注意 |
|---|---|---|
| 应用图标 | [严格检查](presets/icons.toml) 或 [跨密度检查](presets/icons-density.toml) | 同底板的不同按钮可能有完全相同的外轮廓。检查内部符号、角标和选中状态 |
| 简单插画 | [插画](presets/illustrations.toml) | 能找出部分换色版本。颜色本身可能代表不同含义 |
| 风景照片 | [风景](presets/landscapes.toml) | 适合检查缩放和转码。大幅裁剪或改变视角容易漏检 |
| 人像 | [人像](presets/portraits.toml) | 适合查同一张照片的副本，不能判断两张照片是否为同一个人 |
| 简约线条日漫 | [线稿](presets/lineart.toml) | 重点检查笔画变化，避免大片留白干扰判断 |
| 应用截图、数据图表 | [截图与图表](presets/screens.toml) | 小字和数值变化可能仍获高分，请打开原图核对 |
| 商品图 | [商品](presets/products.toml) | 同款不同色可能属于不同商品，注意核对颜色 |
| 黑白日漫、彩色韩漫、美漫 | [漫画](presets/comics.toml) | 适合查同画幅重编码。相同构图下对白、网点或局部颜色的变化可能被忽略 |

预设是便于试用的参数组合，仍需用自己的样本核对效果。[分数解读与场景对照](docs/scenes.md)说明了颜色、轮廓、结构和综合分的含义，并列出各类图片的实测结果。

可单独设置颜色、轮廓和结构分下限，也可指定三项权重。例如以下命令要求结构分至少为 95%，颜色、轮廓、结构权重分别为 30%、10%、60%。

```sh
pickin scan app.apk -l similar --min-structure 0.95 --weights 3,1,6
```

## 查看报告

网页默认按两图合计体积降序排列，可切换排序字段和方向。用「相似图片」并排查看、滑动叠加或检查差异图，用「相同哈希」查看所有副本路径和多余副本体积。解压后的总大小不等于删除资源后安装包会缩小的体积。

方向键切换候选，`/` 搜索，`M` 标记。关闭网页前可将标记导出为 JSON。像素相同但文件编码不同的分组详情见 JSON 的 `pixels` 字段。

## 例图与实测结果

上排为图标、插画、风景和人像，下排为网点日漫、线稿日漫、彩色韩漫和美漫。

![上排为折纸鸟、帆船、山湖、人像，下排为男性骑行者的两种日漫画法、韩漫和美漫](docs/preview/gallery.jpg)

从仓库根目录扫描这 25 个样本，打开生成的单文件 HTML 即可复核。

```sh
pickin scan examples/images -l similar -o examples.html
```

| 扫描级别 | 实测结果 |
|---|---|
| `exact` | 找出帆船 PNG 的 1 组完全相同副本 |
| `visual` | 另找到 1 组同像素的帆船 PNG 和 WebP，以及 6 对照片与漫画的缩放或压缩版本 |
| `similar` | 又找到 128×128 和 16×16 的折纸鸟图标，共 7 对视觉匹配 |

[分场景对照](docs/scenes.md)展示了原图、变体和不同画面，还包括截图文字、图表数值和商品颜色变化的实测结果。

## 性能与兼容性

[新旧版本对照测试](docs/bench.md)可复测扫描时间、峰值内存和输出一致性。默认候选预算仍为 64。缩放保留原有三角滤波和舍入规则，缓存版本已更新为 `rgba16-edges-v2`。升级后首次扫描将重新提取特征。启用了同名合并的工程请重新生成完整基线，以便按合并后的资源数比较。Rust 库的 `Feature.thumbnail` 和 `Feature.edges` 从 Base64 字符串改为原始字节 `Box<[u8]>`，直接访问字段的调用方需要调整。

## 文档

- [产物扫描](docs/artifacts.md) · [源码扫描](docs/source.md)
- [CLI 参数、路径过滤、宽高比与性能调优](docs/cli.md)
- [场景预设和图标、照片、漫画对照样本](docs/scenes.md)
- [JSON、HTML、特征文件和增量报告格式](docs/report.md)
- [Python 与外部缓存 API](docs/cache.md)
- [外部匹配器 API](docs/matcher.md)
- [测试与性能评估](docs/bench.md)

## 发布版本

维护者将 `Cargo.toml` 和 `Cargo.lock` 中的项目版本同步更新并提交后，推送对应的 `vX.Y.Z` 标签。以 0.2.0 为例。

```sh
git tag v0.2.0
git push origin v0.2.0
```

[GitHub Actions](https://github.com/zhouzhouyou/pickin/actions/workflows/check.yml) 在三个系统上测试并打包。标签版本必须与程序版本一致。四个构建全部成功后，工作流自动创建 GitHub Release，上传压缩包和校验文件。普通分支推送不会发布版本。

## 安全警告

仅适用于可信内网构建产物、配置、命令和缓存。项目未针对恶意编码、畸形图片、解压炸弹等攻击设计防护，也不会修复此类安全漏洞。不要用于处理不可信上传。

## 致谢

项目使用 [Rayon](https://github.com/rayon-rs/rayon) 并行处理图片，使用 image、heifer、resvg 和 car-parser 读取图片与资源目录。完整依赖见 [Cargo.toml](Cargo.toml)。

图标对照样本包含 [Google Material Design Icons](https://github.com/google/material-design-icons) 和 [Lucide](https://github.com/lucide-icons/lucide)。彩色圆角图标由本项目绘制。场景插画、照片和漫画由 AI 生成，人物为虚构形象。

## 许可

本项目采用 [MIT License](LICENSE)。第三方图标保留各自许可，见 [Material 的 Apache 2.0 许可](examples/icons/material/LICENSE) 和 [Lucide 的 ISC 与 MIT 许可](examples/icons/lucide/LICENSE)。
