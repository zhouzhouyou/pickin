# 外部匹配器 API

`matcher` 让自己的程序决定**哪些图片值得比较，以及每对图片有多像**。例如，团队已有一套透明图标相似度规则，可以继续用 CLI 读取 APK、过滤路径、去重、提取特征和生成报告，只替换中间的视觉匹配步骤。

| 目标 | 使用方式 |
|---|---|
| 继续使用内置评分，只想比较更多候选 | 调大 `--candidates`，或选 `--algorithm pruned` |
| 缩短重复扫描的特征提取时间 | 使用缓存。匹配器接收的是已经提取好的特征 |
| 自定义候选搜索或评分 | 设置 `matcher`。自定义程序负责整个视觉匹配步骤，包括候选选择和评分 |
| 自己使用原图提取全新特征 | matcher 没有原图。需要在 Rust 库扩展提取逻辑或自行读取原图 |

外部匹配只对 visual、similar 生效。每次扫描调用一次，一次接收所有输入去重后的代表。文件哈希组和同像素组仍由工具生成。diff 在匹配完成后再过滤历史结果。

## 从 Python 调用

仓库提供了[按透明度比较图标的示例](../examples/matcher.py)。该示例忽略颜色，对完全不透明的图片可能打出满分，仅供验证接口。

```sh
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
export PYTHONPATH="$PWD/python:$PWD/examples"
```

```python
from pickin import scan
from matcher import match

report = scan("app.apk", level="similar", matcher=match, candidates=64,
              threshold=0.95, output="report.json")
print(len(report["visual"]))
```

自己的函数只需接收一个字典并返回匹配项列表或生成器。可以和 `cache=cache` 同时使用。Python 驱动通过 `--matcher=-` 在当前进程执行回调，无需单独启动匹配脚本。

## 从 CLI 调用

```sh
pickin scan app.apk -l similar -t 0.95 --candidates 64 \
  --matcher python3 --matcher examples/matcher.py -o report.json
```

等效 TOML 配置如下。

```toml
inputs = ["app.apk"]
level = "similar"
threshold = 0.95
candidates = 64
matcher = ["python3", "examples/matcher.py"]
output = "report.json"
```

命令从 stdin 读取一个 JSON 对象，向 stdout 写一个 JSON 数组，日志写到 stderr，然后退出。命令行显式给出 `--algorithm indexed` 可取消 TOML 的 matcher。若命令行也传入 `--matcher`，则使用命令行的 matcher。

## 输入字段

| 字段 | 含义 |
|---|---|
| `op`、`version` | 固定操作 match 和特征版本，当前为 rgba16-edges-v2 |
| `samples` | 数组，同一像素内容只提供一个代表。每项包含 id、feature、source |
| `samples[].id` | 报告 groups 的下标，可能不连续。返回时必须使用这个值 |
| `samples[].feature` | width、height、pixel_hash、thumbnail、edges。thumbnail 为 Base64 编码的 16×16 RGBA 字节，edges 为 Base64 编码的 680 字节边缘数据 |
| `samples[].source` | 开启 cross_only 且该像素组仅来自一个输入时为输入下标，否则为 null。两个非空且相等的来源可以跳过 |
| `threshold` | 最低综合分，包含边界值 |
| `similar` | similar 时为 true，visual 时为 false |
| `aspect_tolerance` | 宽高比容差，0.05 表示 5%，null 表示关闭 |
| `candidates` | 建议每个代表主动选取的候选数，默认 64。外部代码需自行控制工作量 |

## 返回值

假设输入的代表 ID 包括 0 和 3，可以返回以下数组。无命中返回 `[]`。

```json
[{"left":0,"right":3,"score":0.97,"reason":"custom"}]
```

left 和 right 是不同的有效代表 ID，score 必须在 0 到 1 之间。reason 可省略，默认 external。可选数值字段为 rgba_score、shape_score、structure_score，缺少的分数在网页上显示为横线。

工具会再次检查综合分与分项下限、来源和宽高比，再合并顺序相反或重复的图片对，保留最高分。工具不会替外部程序限制候选量。若直接遍历 1 万张代表图的所有组合，仍会产生约 5 千万次比较。建议先在小样本验证，再测量大包耗时与内存。
