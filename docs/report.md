# 报告格式

`scan` 和 `diff` 的机器接口是 UTF-8 JSON 对象。使用 `-o report.json` 写文件，或用 `--json` 输出到 stdout。默认终端文本供人阅读，先列出问题再汇总，不建议在 CI 中解析文本。

## 如何读问题

三个数组分别记录不同类型的问题。所有下标从 0 开始，且仅在本份报告内有效。数组为空表示该类没有报告项，也可能是扫描级别未启用该类检查。

| 字段 | JSON 类型 | 含义 |
|---|---|---|
| `exact` | 整数数组 | 每个数字指向一个 `groups` 项，该项中的文件字节相同。每组只报告一次 |
| `pixels` | 整数数组的数组 | 每个内层数组是一组像素相同、文件 SHA-256 不同的 `groups` 下标 |
| `visual` | 对象数组 | 每项是一对视觉相似的代表。对象中的 `left` 和 `right` 都是 `groups` 下标 |

例如 `"exact":[2]` 表示查看 `groups[2].files` 就能找到这一组的全部路径。`"pixels":[[0,3]]` 表示第 0 组与第 3 组的像素相同。一个文件组可以同时出现在多类结果中，不能直接把各类体积相加作为优化收益。

```python
import json
from pathlib import Path

report = json.loads(Path("added.json").read_bytes())
groups = report["groups"]
for i in report["exact"]:
    group = groups[i]
    copies = group.get("logical_count", len(group["files"]))
    extra = (copies - 1) * group["bytes"]
    print(group["sha256"], extra, group["files"])
for ids in report["pixels"]:
    print([groups[i]["files"] for i in ids])
for pair in report["visual"]:
    print(pair["score"], groups[pair["left"]]["files"], groups[pair["right"]]["files"])
```

### 文件索引 groups

每个不同文件 SHA-256 对应一个对象。即使只输出新增问题，索引仍覆盖当前扫描的全部入选文件。判断是否有问题请读取三个问题数组。

| 字段 | JSON 类型 | 含义 |
|---|---|---|
| `sha256` | 字符串 | 文件内容的 SHA-256，小写十六进制 |
| `files` | 字符串数组 | 全部文件路径。归档条目形如 `app.apk!/r/icon.png` |
| `logical_count` | 可选整数 | 同一摘要内按同名规则合并后的资源数。省略时按 `files` 长度计数 |
| `sources` | 整数数组 | 与 files 一一对应，`inputs[sources[k]]` 为第 k 个文件的输入 |
| `bytes` | 整数 | 一份文件的解压后字节数，.car 转换的资源使用导出大小 |
| `width`、`height` | 整数或 null | 像素尺寸。仅哈希扫描或解码失败时为空 |
| `pixel_hash` | 可选字符串 | 解码后的尺寸和像素摘要。无特征时省略，旧版报告也可能缺失 |
| `error` | 可选字符串 | 解码失败原因。失败文件仍可参与哈希检查 |

### 相似图片 visual

`score` 是 0 到 1 的综合相似度，越高越接近。它不表示概率。`rgba_score`、`shape_score`、`structure_score` 分别是颜色、轮廓、结构分，未提供时为 null。`reason` 为字符串，内置值有 `rgba`（颜色与内容）、`shape`（轮廓）、`foreground`（前景差异）、`weighted`（自定义加权）。外部匹配器可以自定义，未指定时填 `external`。

[分数解读与配置](scenes.md#怎么看分数)解释了各分项的含义、缺失值和筛选方式。

同一像素组只选一个代表参与视觉比较。开启 `--cross-only` 时，如果两个代表只存在于同一个输入，报告会选取像素相同的另一种编码来展示跨输入的匹配，评分和配对数量不变。需要展开所有编码时，可按 `pixel_hash` 关联 groups。动画只比较主图或默认帧。

## CI 相对路径

`--relative-paths` 对扫描、增量报告和 `--snapshot` 同时生效。设置后，`groups[].files` 中的 `/ci/build-42/app.apk!/r/a.png` 变为 `r/a.png`。目录以该输入目录为根，单张图片使用文件名。路径分隔符统一为 `/`，嵌套资源保留容器边界，如 `Payload/App.app/Assets.car!/icon.png`。

`inputs` 按传入顺序使用 `input-1`、`input-2` 等标识，`sources` 仍是从 0 开始的下标。例如两个包包含相同文件时，以下字段分别属于报告及其中一个文件组。

```json
{"inputs":["input-1","input-2"],"relative_paths":true,"groups":[{"files":["r/a.png","r/a.png"],"sources":[0,1]}]}
```

相对路径仅影响路径展示和保存。增量判断使用内容摘要，旧版带完整路径的基线仍可直接读取。HTML 生成时仍从原产物读取预览，多输入时用输入标识区分同名路径。需要保留输入顺序与构建产物的对应关系时，可在 CI 中单独记录。

## 增量口径

`--baseline` 读取上次完整扫描的 JSON，按上次实际报告的问题过滤当前结果，无需访问旧产物。完整报告没有 `diff` 字段。增量报告增加以下对象，数字表示本次排除的旧问题数。

```json
{"diff":{"excluded_exact":2,"excluded_pixels":1,"excluded_visual":15}}
```

| 类型 | 何时计入新增 |
|---|---|
| 相同哈希 | 该 SHA-256 首次出现重复，或该组资源数增加。启用同名合并时，增加同一资源的别名不会触发新增 |
| 相同像素 | 首次报告该组，或组中出现新的文件 SHA-256。仅增加已有编码的相同副本只影响 exact |
| 视觉相似 | 两端像素摘要构成的无序对未在基线中报告。左右交换、代表文件变化或分数变化本身不算新增 |

路径、输入顺序和组下标不参与判断。新增组展示完整的当前成员。修改扫描范围、阈值或匹配器可能让之前未报告的问题成为新增。旧版报告没有像素摘要时，工具用仍存在的文件 SHA-256 和旧像素分组关联。若某一端的所有旧编码都已被替换，可能重新报告。

`--snapshot current.json` 保存过滤前的完整扫描，可供下一次使用。增量报告不能作为下一次基线，否则无法知道已排除的历史问题。过滤只作用于问题数组，统计、警告和错误仍反映当前整次扫描。

## 其他顶层字段

| 字段 | JSON 类型 | 含义 |
|---|---|---|
| `relative_paths` | 可选布尔值 | true 表示相对于各输入根目录记录，默认省略 |
| `inputs` | 字符串数组 | 本次输入路径或输入标识，顺序与 sources 下标对应 |
| `algorithm` | 字符串 | indexed、pruned、exhaustive、external 或 none（仅哈希） |
| `scoring` | 可选对象 | 自定义分项设置，含 min_rgba、min_shape、min_structure 和 weights（颜色、轮廓、结构顺序）。未设置的项为 null，全部使用默认值时省略对象 |
| `threshold` | 数字或 null | 生效的最低视觉分，未进行视觉匹配时为 null |
| `aspect_tolerance` | 数字或 null | 宽高比相对容差，0.05 表示 5%，关闭时为 null |
| `cross_only` | 布尔值 | 是否只报告跨输入问题 |
| `cache_hits`、`extractions` | 整数 | 命中缓存的唯一摘要数、本地特征提取尝试次数（包括失败） |
| `warnings` | 字符串数组 | 扫描警告，另检查 groups 中的 error |
| `stats.representatives` | 整数 | 参与视觉匹配的像素代表数 |
| `stats.possible_pairs` | 整数 | 过滤前所有代表的理论配对数 |
| `stats.candidates` | 整数或 null | 实际检查的候选数，仅哈希或外部匹配时为 null |
| `stats.approximate` | 布尔值 | 是否可能因近似检索漏报。外部匹配按近似处理 |

## 其他输出

- **features JSONL** 每个成功取得特征的唯一文件摘要一行。每行含字符串 `version`、`sha256` 及对象 `feature`。当前版本 `rgba16-edges-v2` 含整数 width、height，字符串 pixel_hash、thumbnail、edges。后两项为 Base64 编码的二进制数据。此文件不含问题列表，不能作为基线。
- **离线 HTML** 内嵌脚本和预览。相似图片按对展示，相同哈希按组展示全部路径，同像素组只显示数量。相同哈希的多余副本体积按合并后的资源数减一估算，单位为解压后的字节。网页可能包含内部资源，请按原产物的保密级别处理。
- **网页导出的 review.json** 含输入名称数组 `inputs` 和已标记的相似对数组 `pairs`。每对保留 visual 字段，附加 `a`、`b` 两个对象（names 路径数组、w、h、bytes、sha），以及排序数据 total、max、min、gap（字节）、pixels（较大的像素数）、path（两条代表路径拼接）。不含预览数据，不能用作扫描基线。
