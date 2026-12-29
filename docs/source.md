# 源码扫描

直接扫描资源所在的目录。普通目录不需要配置。Git 工作区内自动应用上级和嵌套的 `.gitignore` 规则，包括 `!` 例外。工具跳过 `.git`，不查询 Git 索引，已跟踪的文件若匹配忽略规则也会跳过。可用 `--no-gitignore` 关闭这项过滤。

```sh
pickin scan . -o full.json --html review.html
pickin scan . --preset android --scope artwork --scope shared/images -o selected.json
```

## 目录范围与平台预设

`--scope` 接收相对输入根目录的目录名或路径 glob，可重复传入，取并集。命中目录时包含其子树，重叠范围中的文件只扫描一次。省略时递归扫描整个目录。构建系统可以直接传入本次会共同打包的目录。互斥的变体或独立应用请分开运行，分别保留基线。PicKin 不解析构建脚本，也不推断模块依赖或覆盖顺序。

预设内置于可执行文件，只排除常见的无关目录，不限定资源必须放在哪个模块或 source set。可查看或复制下表链接的 TOML。

| 预设 | 默认跳过 | 额外处理 |
|---|---|---|
| [android](../presets/android.toml) | 常见测试、构建输出及 Java、Kotlin、AIDL 代码目录 | Android 同名资源过滤、简单矢量 XML |
| [ios](../presets/ios.toml) | DerivedData、.build、Tests、UITests | 保留资源目录和图片集 |
| [harmony](../presets/harmony.toml) | 常见测试、构建输出和 ETS 代码目录 | 保留自定义资源位置 |
| [kmp](../presets/kmp.toml) | 常见测试、构建输出及 Java、Kotlin 代码目录 | 保留共享和平台资源 |

### MonoRepo 中的分散模块

例如 Android 应用资源在 `Android/app`，KMP 模块散布在 `Android`、`KMP` 和其他目录。以下命令选取应用目录及任意深度的共享和 Android 资源。给 glob 加引号，避免 shell 提前展开。

```sh
pickin scan . --preset android \
  --scope Android/app \
  --scope '**/src/commonMain/**' \
  --scope '**/src/androidMain/**' \
  -o selected.json
```

等价的 TOML 可使用花括号合并规则。

```toml
preset = "android"
scope = ["Android/app", "**/src/{commonMain,androidMain}/**"]
```

`Android/app` 下的所有图片都会入选，包括其内部可能存在的其他端资源。需要排除时用 `exclude`。大型仓库若已知模块只分布在少数目录，可分别使用 `Android/**/src/commonMain/**`、`KMP/**/src/commonMain/**` 等带固定前缀的规则，遍历时能跳过无关目录。以 `**/` 开头的规则需要搜索每个未被跳过的目录。

### 自定义目录规则

混合工程可以直接传入自定义规则文件，例如 `pickin -c project.toml scan .`。下面的配置选取两处素材，跳过测试目录，只排除特定名称的图片。

```toml
scope = ["artwork", "shared/images"]
prune = ["**/tests", "**/generated"]
exclude = ["**/placeholder.png"]
relative_paths = true
```

- 目录遍历先应用忽略规则、`scope` 和 `prune`。后者匹配目录本身，命中后不再进入。`--scope` 不会恢复被跳过的目录。
- 文件选择沿用[图片格式](artifacts.md#支持的输入)。`include` 会替换默认格式筛选，`exclude` 优先排除。仅限定目录时用 `scope` 即可。
- 路径相对各自的输入根目录，使用 `/`。`scope`、`prune` 和下文的 `merge.paths` 中，`*` 不跨目录，`**` 可跨目录。`include` 和 `exclude` 沿用原有规则，`*` 可跨目录。
- 命令行数组整项覆盖 TOML，TOML 整项覆盖内置预设。例如 `prune = []` 取消预设的目录排除。目录选项只用于目录输入，检查安装包时另跑一次[产物扫描](artifacts.md)。

## 同名资源过滤

默认按图片内容查重，文件同名仍会报告。Android 预设对 `res/drawable*`、`res/mipmap*` 中的资源按类型和名称识别。例如 `drawable/icon.png` 和 `drawable-night/icon.webp` 属于同一资源，`mipmap/icon.png` 属于另一资源。直接以 `res/` 或 `res/drawable-hdpi/` 等资源目录为输入时，也能识别资源类型和矢量 XML。报告路径仍相对输入根目录。

要关闭 Android 预设中的同名过滤，在 TOML 顶层设置 `preset = "android"` 和 `merge = []`。要自定义，写入一组 `[[merge]]`，完整替换默认规则。下例让两个目录内的 Android 资源共用名称，同时为另一套素材单独定义文件名规则。

```toml
preset = "android"

[[merge]]
paths = ["client/**/res/**", "shared/**/res/**"]
key = "android"

[[merge]]
paths = ["themes/light/**", "themes/dark/**"]
key = "filename"
```

每个文件使用第一条匹配的规则。不同规则之间、没有命中规则的文件之间都保留查重。同一摘要内，同一规则的同名资源只计一次。完整文件索引保留所有入选路径。HTML 的多余副本体积和 `diff` 的重复数量使用合并后的资源数。旧报告没有记录合并数量，升级后应重建启用了这些规则的基线。

内置检索在评分前排除同一资源。使用 `--cross-only` 时，必须存在一对文件同时满足来源不同、资源不同。外部匹配器自行生成候选，PicKin 会对其返回的结果应用相同的过滤条件。

| `key` | 用于比较的名称 |
|---|---|
| `android` | `res/drawable*` 或 `res/mipmap*` 下的资源类型和名称，忽略限定符、扩展名和九宫格的 `.9` 后缀 |
| `filename` | 包含扩展名的文件名，如 `icon.png` |
| `stem` | 去掉最后一个扩展名，如 `icon` |

Android 预设还开启实验性的 `drawable_xml = true`。上述 Android 资源目录中的文本 VectorDrawable 按 1 dp 对应 1 像素渲染，支持平铺路径和字面颜色填充。主题、资源引用、分组变换、描边、选择器和二进制 XML 暂不支持。解码失败会记录错误。`-l exact` 只比较字节。不同编码的同像素分组路径见 JSON 的 `pixels`，HTML 仅显示这类分组数量。

## CI 按 merge-base 检查新增问题

以目标分支与待检查提交的共同祖先为基线。**缓存命中时只跑当前提交的 `diff`，未命中时先在单独的工作树跑一次 `scan`，共两次。** 两次使用同一份配置，并扫描所选范围内的全部文件，才能发现新增图片与旧图片之间的重复。

下面的 Bash 示例在干净的仓库根目录运行。CI 需检出待检查的提交，拉取目标分支及足够历史，设置 `BASE_REF` 为目标分支引用、`REPORT_CACHE` 为工作区外的持久缓存目录，并将扫描规则保存为 `project.toml`。确保 `pickin` 在 PATH 中。

```bash
set -eu
base=$(git merge-base "$BASE_REF" HEAD)
head=$(git rev-parse HEAD)
rules=$(git hash-object project.toml)
binary=$(git hash-object "$(command -v pickin)")
cache="$REPORT_CACHE/$binary/$rules"
mkdir -p "$cache"
baseline="$cache/$base.json"
options=(-c project.toml --relative-paths)

if [ ! -f "$baseline" ]; then
  (
    tmp=$(mktemp -d)
    git worktree add --detach "$tmp/base" "$base"
    trap 'git worktree remove "$tmp/base" && rmdir "$tmp"' EXIT
    pickin scan "$tmp/base" "${options[@]}" -o "$baseline"
  )
fi

pickin diff . "${options[@]}" --baseline "$baseline" \
  --snapshot current.json -o added.json --html added.html
cp current.json "$cache/$head.json"
```

- `current.json` 是本次完整快照，可以在该提交成为共同祖先时复用。`added.json` 和 `added.html` 只展示新增问题，不能作为基线。缓存目录应按仓库隔离。若从外部传入范围、评分参数或匹配器版本，也要将这些值纳入缓存键。
- 同名过滤先于增量比较。例如基线中的两份同名资源被过滤，当前提交将其中一份改为独立名称，即使字节没有变化，也会报告新出现的重复。已有问题只改路径通常不会重复报告。详见[增量口径](report.md#增量口径)。
- 发现重复时进程仍返回 0。CI 可以检查 `added.json` 的 `exact`、`pixels` 和 `visual`。完整报告缓存与[特征缓存](cache.md)可同时使用。

Python 调用同样接受外部目录列表。以下示例假设已准备好两棵工作树，且基线缓存未命中。

```python
from pickin import scan, diff

options = dict(preset="android", scope=["Android/app", "**/src/{commonMain,androidMain}/**"], relative_paths=True)
scan(base_dir, output="base.json", **options)
added = diff(head_dir, baseline="base.json", snapshot="current.json", **options)
```
