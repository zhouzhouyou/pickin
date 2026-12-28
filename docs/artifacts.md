# 产物扫描

检查实际交付的安装包、归档或解包目录。对多份产物可以合并查重，也可以用 `--cross-only` 只看跨输入的重复。

| 目标 | 命令 |
|---|---|
| 只找字节完全相同的文件 | `pickin scan app.apk -l exact` |
| 查找不同尺寸或编码的同一张图 | `pickin scan app.apk` |
| 扩大范围，查看换色和局部差异 | `pickin scan app.apk -l similar -o review.html` |
| 只查两个包之间的重复 | `pickin scan app.apk sdk.zip --cross-only` |
| 使用自己的配置 | 修改 [scan.toml](../scan.toml) 的输入路径后运行 `pickin -c scan.toml` |

## 支持的输入

| 输入 | 默认检查范围 |
|---|---|
| Android APK | `res/`、`r/`、`assets/` 下的图片，可自定义路径 |
| Android AAB、iOS IPA、ZIP | 包内所有符合图片扩展名的文件 |
| 目录、解包后的 `.app` | 递归检查子目录 |
| iOS `Assets.car` | 可导出的图片和裁剪变体，支持直接传入或从包内读取 |
| 单张图片 | 可传入多张图片，也可与目录、归档一起比较 |

支持 PNG、APNG、WebP、AVIF、JPG/JPEG/JFIF、HEIC/HEIF、GIF、BMP、ICO、TIFF 和简单 SVG。支持常见 Apple CgBI PNG。动画和序列只比较默认帧或主图。

ZIP 支持 Store 和 Deflate，同名条目按归档顺序分别扫描，不展开嵌套归档。默认不检查 JPEG XL，不渲染 Android 二进制矢量 XML、PDF 或 SVG 中的文字和外部位图。`.car` 按容器路径过滤，部分资源需转成 PNG，报告中的大小不能直接换算成包内占用。无法导出的条目请查看扫描警告。

目录位于 Git 工作区时会遵循适用的 `.gitignore`。如需包含被忽略的产物，使用 `pickin scan unpacked/ --no-gitignore`。直接传入的归档和图片不受此规则影响。

## CI 增量检查

先生成一次完整 JSON。之后每次构建只查看新增问题，并保存下一轮的完整基线。

```sh
pickin scan old.apk -l similar --relative-paths -o previous.json
pickin diff new.apk -l similar --relative-paths --baseline previous.json \
  -o added.json --html added.html --snapshot current.json
```

加上 `--relative-paths` 后，报告只保存包内路径，例如 `res/drawable/logo.png`。CI 工作目录和 APK 文件名不会写入基线。多输入通过 `sources` 区分。可在 TOML 设置 `relative_paths = true`。

Python 可调用 `diff("new.apk", level="similar", relative_paths=True, baseline="previous.json", snapshot="current.json")`，从 `pickin` 导入 `diff`。已有脚本也可以直接给 `scan` 加 `baseline`。

- 只改文件名、包名或顺序不会增加问题。同哈希文件从两份增加到三份会重新报告整组。完整规则见[增量口径](report.md#增量口径)。
- 下次构建使用 `current.json` 作为基线。`added.json` 仅含新增问题，不能用作基线。建议两次使用相同的路径规则、级别、阈值和匹配配置。
- 增量模式仍扫描当前产物。配合特征缓存可以复用之前的计算。缓存键由特征版本（当前为 `rgba16-edges-v2`）和文件 SHA-256 组成。`--cross-only` 用于检查输入之间的共同资源，不会排除历史问题。

发现重复时退出码仍为 0。CI 可检查 JSON 中的 `exact`、`pixels`、`visual` 是否为空来决定是否拦截。
