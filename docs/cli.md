# CLI 与 TOML 配置

```text
pickin [OPTIONS] [ACTION] [INPUTS]...
```

直接传文件时先写动作，例如 `pickin scan app.apk assets.zip`。也可以只传 `pickin -c scan.toml`。所有相对路径从命令的工作目录解析。

| 位置参数 | TOML | 用途 |
|---|---|---|
| `scan` | `action = "scan"` | 默认。检查当前输入，提供基线时只输出新增问题 |
| `diff` | `action = "diff"` | 强制要求提供完整 JSON 基线，适合 CI |
| `features` | `action = "features"` | 只提取特征，输出 JSONL。不能指定 HTML、基线或快照 |
| `INPUTS...` | `inputs = ["app.apk", "images"]` | 至少一个归档、目录、Assets.car 或图片。默认合并检查，归档支持 ZIP、APK、AAB、IPA，APK 默认检查 res/、r/、assets/ 下的图片 |

命令行显式设置的字段优先。输入、路径规则和命令参数数组整项替换，开关在任一处开启即生效。长参数在 TOML 中将连字符改成下划线。下面的示例可以直接存为 TOML，更多选项见 [scan.toml](../scan.toml)。

```toml
action = "diff"
inputs = ["new.apk"]
level = "similar"
baseline = "previous.json"
snapshot = "current.json"
output = "added.json"
html = "added.html"
exclude = ["**/debug/**"]
aspect_tolerance = "10%"
```

## 扫描

| 参数 | TOML 字段 | 说明 |
|---|---|---|
| `-c, --config FILE` | 无 | 读取指定 TOML，不自动加载 |
| `--preset NAME` | `preset` | 目录预设，可选 android、ios、harmony、kmp。详见[源码扫描](source.md) |
| `--scope GLOB` | `scope` 字符串数组 | 可重复。支持相对目录和路径 glob，取并集，保留默认格式筛选。见 [MonoRepo 示例](source.md#monorepo-中的分散模块) |
| `--prune GLOB` | `prune` 字符串数组 | 可重复。匹配目录本身，替换预设中的跳过目录列表 |
| `--no-gitignore` | `no_gitignore` 布尔值 | 不应用 Git 工作区的 .gitignore |
| 仅 TOML | `merge` 表数组 | 自定义同名资源规则，设为 [] 关闭，见[规则示例](source.md#同名资源过滤) |
| 仅 TOML | `drawable_xml` 布尔值 | 选取 Android Drawable XML，Android 预设默认开启 |
| `-i, --include GLOB` | `include` 字符串数组 | 可重复。替换默认路径和扩展名规则，例如 `-i 'r/**/*.png' -i 'assets/**/*.webp'` |
| `-x, --exclude GLOB` | `exclude` 字符串数组 | 可重复。排除优先，默认空 |
| `--cross-only` | `cross_only` 布尔值 | 只找不同输入之间的重复。查单包内部时保持默认 false |
| `-l, --level LEVEL` | `level` | `exact` 仅文件哈希，`visual` 默认，增加同像素及视觉匹配，`similar` 扩大相似范围 |
| `-t, --threshold N` | `threshold` | 最低综合分，含边界，0 到 1。visual 默认 0.94，similar 默认 0.80。对严格重复无影响 |
| `--min-rgba N` | `min_rgba` | 颜色和透明度分数下限，0 到 1 |
| `--min-shape N` | `min_shape` | 轮廓分下限，0 到 1。缺少轮廓的图片对不通过 |
| `--min-structure N` | `min_structure` | 结构分下限，0 到 1 |
| `--weights R,S,T` | `weights` | 依次为颜色、轮廓、结构的相对权重，例如 `--weights 3,1,6` |
| `--aspect-tolerance VALUE` | `aspect_tolerance` | 默认 0.05。可用非负小数、百分比、`off`，后两者在 TOML 加引号。例如 24×24 和 96×96 宽高比相同，设 0 仍能比较。24×24 和 26×24 相差约 8.33%，设 10% 可比较 |
| `--algorithm NAME` | `algorithm` | 决定哪些图片对进入视觉评分。日常用 `indexed`，完整核对用 `pruned`，验证用 `exhaustive` |
| `--candidates N` | `candidates` | 默认 64，正整数。增大可减少漏检，通常增加计算量和内存。下方有实测 |
| `-j, --jobs N` | `jobs` | 正整数，设置并行工作线程数，默认使用环境变量 RAYON_NUM_THREADS 或可用并行度 |

## 自定义视觉评分

以下设置可保存到 TOML，再用 `pickin -c scores.toml scan app.apk` 运行。CLI 中的 `--weights` 整组替换配置值。各分项下限可独立覆盖。

```toml
level = "similar"
threshold = 0.80
min_rgba = 0.90
min_shape = 0.85
min_structure = 0.88
weights = [3, 1, 6]
```

下限均包含边界，默认不限制。所有已设下限和综合分必须同时通过。分项缺失时无法通过对应下限。外部 matcher 也适用下限，需返回相应分项。它自行计算综合分，不能同时指定内置权重。

省略 weights 保持默认评分。指定时传三个非负有限数，至少一项为正。工具计算可用分项的加权平均值，不再用结构分封顶。缺少轮廓时去掉对应权重，若其余权重为零则跳过该对。加权会减少可提前排除的候选，可能增加耗时。

内置匹配使用轮廓下限或正轮廓权重时，未指定级别会自动选择 similar。若配置已指定 visual，请显式传 `-l similar`。exact 和 features 不接受评分设置。仅在视觉匹配中生效，严格重复组不受影响。调整配置后建议重新生成增量基线。

## 宽高比

`--aspect-tolerance` 控制两张图宽高比的相对差，计算方式为 `max(w1/h1, w2/h2) / min(w1/h1, w2/h2) - 1`。它与分辨率倍数无关，边界值包含在内。CLI、TOML 和 Python 都接受以下值。

| 参数 | 24×24 对 96×96 | 24×24 对 26×24 |
|---|---|---|
| `0` | 允许 | 跳过 |
| `5%` 或 `0.05`（默认） | 允许 | 跳过 |
| `10%` 或 `0.10` | 允许 | 允许 |
| `off` | 允许 | 允许 |

允许比较仍须满足候选检索和分数条件。关闭过滤时，比例差异较大的图片也能参与比较，可能增加误报。TOML 中百分比和 off 需加引号。

## 路径过滤

`include` 非空时替换默认路径和扩展名筛选，允许无后缀资源。`exclude` 优先。规则匹配包内路径、目录相对路径或直接输入的文件名，区分大小写，`*` 可跨目录。例如 `-i 'r/**/*.png' -i 'custom/**' -x '**/debug/**'`。

目录即使以 `.apk` 结尾也按普通目录递归扫描。只有 APK 归档默认限制为 `res/`、`r/` 和 `assets/`。

## cross_only 只看不同输入之间的重复

假设 `app.apk` 中有两份相同的首页图标和一份搜索图标，`sdk.zip` 里有相同的搜索图标和两份相同的设置图标。三种图标互不相似。

| 命令 | 会报告哪些问题 |
|---|---|
| `scan app.apk` | 首页重复 |
| `scan app.apk sdk.zip` | 首页、搜索、设置都重复 |
| `scan app.apk sdk.zip --cross-only` | 只有搜索，因为两个包都包含它 |
| `scan app.apk --cross-only` | 没有结果，整个 APK 仅算一个输入 |

一个路径参数算一个输入。想比较两个模块时，传 `scan res/a res/b --cross-only`。只传父目录 `res` 会把两个模块视为同一个输入。此选项同时约束哈希、像素、视觉三类结果。跨输入的重复组仍保留组内所有路径。要找新版首次引入的问题，请使用 `diff` 和旧版 JSON 基线。

## algorithm 决定搜索范围

先按文件哈希、像素去重，每种像素内容留一张代表图。下面三种策略只影响代表图的视觉比较。它们使用同一套分数和阈值，对 exact、pixels 结果没有影响。

| 选项 | 怎么选图片对 | 适用场景与代价 |
|---|---|---|
| `indexed`（默认） | 按多个图像特征排序，只在邻近图片中找候选。没有入选的图片对不会打分 | 万张资源的日常 CI。工作量受 candidates 限制，可能错过相似图 |
| `pruned` | 在完整搜索范围内，能提前判定达不到阈值时就跳过后续计算 | 用来检查 indexed 漏了多少。目标是与 exhaustive 得到相同结果。最坏仍需遍历所有图片对，尤其是 similar 模式 |
| `exhaustive` | 对通过来源和宽高比限制的每一对都完整打分 | 小样本验证。1 万张代表图最多需要比较 49,995,000 对 |

`level` 决定检查哪些类型，`threshold` 决定多少分才报告，`algorithm` 决定搜索范围。降低阈值无法找回 indexed 从未选中的图片对。

## candidates 对速度、内存和漏检的影响

`--candidates 64` 表示每张代表图最多主动选 64 个候选，其他图也可以选中它。它不限制最终输出条数，也不控制线程、图片解码或缓存批次。内置策略中仅 indexed 使用这个值。外部 matcher 会收到该值，自行决定如何使用。

- 增大时，通常要保存和比较更多候选，可能找回此前漏掉的匹配。缩小时，能降低候选存储和比较成本。
- 若有 1 万张代表图，设 64 最多产生 64 万次候选选择，设 128 最多 128 万次。候选下标使用 32 位整数，初始预留约为 2.4 MiB 和 4.9 MiB。分配扩容、特征、解码和输出另计。
- 代表图数量不超过 `candidates + 1` 时，indexed 已覆盖所有配对。更大的值不会增加覆盖率。

### 同一 APK 的实测

某 APK，macOS ARM64，release，`-l similar -j 4 --json`，无外部缓存和 HTML。先运行一次 pruned 作对照，再轮换顺序各跑三次 indexed，耗时和进程峰值内存取中位数。

| candidates | 实际检查对数 | 达标对数 | 比 pruned 少的对数 | 整次耗时 | 峰值内存 |
|---:|---:|---:|---:|---:|---:|
| 16 | 17,055 | 1,305 | 1,659 | 1.58 秒 | 165.4 MiB |
| 64 | 70,664 | 2,089 | 875 | 1.60 秒 | 167.8 MiB |
| 128 | 142,156 | 2,366 | 598 | 1.60 秒 | 165.8 MiB |

pruned 检查 2,381,137 对，2,964 对达标。这些是达到阈值的候选，未逐对人工确认。此包的总耗时和峰值内存变化很小，不能据此推断调大 candidates 会降低内存。看 JSON 的 `stats.candidates` 可了解去重、来源和比例过滤后实际检查的对数。

建议先用 64，再对同一包尝试 128，并用 pruned 核对差集。若 CI 更关心不漏掉任何达标组合，且实测耗时可接受，可以直接选 pruned。

## 输出与基线

| 参数 | TOML 字段 | 说明 |
|---|---|---|
| `--relative-paths` | `relative_paths` 布尔值 | 相对于每个输入根目录记录文件路径，隐藏本机目录和外层包名。默认关闭 |
| `--baseline FILE` | `baseline` | 上次完整扫描的 JSON 路径。与 scan 一起使用等同于 diff |
| `--snapshot FILE` | `snapshot` | 另存过滤历史问题之前的完整 JSON。与基线、输出、HTML 分别使用不同路径 |
| `-o, --output FILE` | `output` | 扫描写 JSON，features 写 JSONL。扩展名为 .html 时仅写网页，优先于 --html |
| `--html FILE` | `html` | 输出离线网页。配合 `-o report.json` 或 `--json` 可同时获取 JSON，单独使用时省略终端摘要 |
| `--json` | `json` 布尔值 | 扫描结果在 stdout 使用 JSON，默认逐行文本和摘要。已指定输出文件时写到文件 |
| `-h, --help` | 无 | 显示帮助 |
| `-V, --version` | 无 | 显示版本 |

输出目录需事先存在。输出文件不能与扫描输入、基线或其他输出指向同一文件。CLI 先在目标目录写临时文件，生成成功后逐个原子替换，最后更新快照。多个输出之间不保证整体原子性。

解码失败与警告写入 stderr。参数、读取、缓存、外部命令或写入失败时返回非零。详见[报告格式](report.md)。

## Python 与外部命令

| 参数 | TOML 字段 | 说明 |
|---|---|---|
| `--cache-command PATH` | `cache_command` | 每批启动一次，只查不写。适合已有的只读程序 |
| `--cache-worker ARG` | `cache_worker` 字符串数组 | 一次扫描只启动一个进程，所有批次复用。再次运行 CLI 时重新启动。exact 不启动 |
| `--cache-stdio` | 无 | 让 Python 父进程处理缓存，多个扫描可以共用一个连接 |
| `--matcher ARG` | `matcher` 字符串数组 | 用自定义程序决定哪些图片配对及相似度得分。每次视觉扫描调用一次，替换内置视觉匹配 |

worker 和 matcher 的命令名、每个参数都各写一次选项。例如 `--cache-worker python3 --cache-worker examples/http_worker.py`。参数以短横开头时使用等号形式。Python 驱动会自动设置通信参数。

- [外部缓存](cache.md)说明读写接口、进程启动次数、HTTP 连接复用和自定义请求头。
- [外部匹配器](matcher.md)说明如何接管配对与评分，以及传给 Python 的字段。
