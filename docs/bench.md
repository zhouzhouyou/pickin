# 测试与性能评估

```sh
cargo test --locked
cargo build --release --locked --bins --examples
PYTHONPATH=python:examples:bench PICKIN_BIN=target/release/pickin python3 tests/ci.py
python3 bench/accuracy.py
python3 bench/scale.py
python3 bench/icons.py target/icons.apk
target/release/pickin features target/icons.apk > target/features.jsonl
python3 bench/run.py -c bench/config.toml target/features.jsonl > target/timing.json
```

- [准确性回归](../bench/accuracy.py) 使用不透明底色、圆形底板和透明镂空三组样本，每组 10 种图案，每种有原版、换色和缩放版。每组穷举 30 对同款、405 对不同款，避免近似索引影响评分测试。
- [规模测试](../bench/scale.py) 在临时目录生成打乱顺序的 2,500 组图标，共 10,000 张不同像素的 PNG。检查候选上限和跨分辨率、角标、换色的已知配对召回，similar 检查全部六种组合。默认样本五种须达到 2,500 对，角标与换色须至少 2,499 对。出现跨图标误报、重复配对或自配对即失败。耗时包含进程启动、扫描和输出。支持 --seed、--families、--jobs、--candidates。临时 APK 和报告自动删除。
- [算法 benchmark](../bench/run.py) 需要 Python 3.11+。固定特征、阈值、线程环境，默认预热 2 轮、正式运行 12 轮。每组随机起始顺序后轮换，串行启动独立进程。algorithm 从 JSON 解析后开始，含建索引和配对。process 还包含启动、输入解析、Base64 解码和输出。两项均报告原始样本、中位数和 P95，不含原图解码和特征提取。
- [配置](../bench/config.toml) 中 commands 可注册任何可执行命令，包括 [Python 参考实现](../bench/reference.py)。框架追加按 pixel_hash 去重的 JSONL 路径和阈值，命令返回 `{"ns":12345,"pairs":[[0,1]]}`。行号从 0 开始。严格模式逐对核对，不同检索策略可设 require_equal=false 查看相对首个算法的集合差异。每种算法跨轮结果仍须一致。不要在万张规模下直接运行穷举基准。

## 新旧版本对照

[compare.py](../bench/compare.py) 只依赖 Python 标准库。下面的命令在临时目录构建基线，当前工作区保留新版。macOS 可在第一条对照命令末尾附加 `--catalog /System/Applications/Maps.app/Contents/Resources/Assets.car`。其他系统可以指定自己的资源目录文件，宜选择有少量精确重复的样本。

```sh
baseline=$(mktemp -d)
git archive b1d397d | tar -x -C "$baseline"
cargo build --release --locked --manifest-path "$baseline/Cargo.toml" --target-dir "$baseline/target"
cargo build --release --locked
python3 bench/compare.py "$baseline/target/release/pickin"
python3 bench/compare.py "$baseline/target/release/pickin" --families 25000 --runs 3
python3 bench/scale.py --families 25000
```

每个用例让两个版本各预热一次，再轮换先后顺序，串行启动独立进程。每轮核对完整输出的 SHA-256，包括预热轮，差异会终止测试。时间含进程启动、读包、处理和写文件，不含生成样本及校验输出。峰值常驻内存取自 macOS 的 `/usr/bin/time -l` 或 Linux 的 GNU time，未采集时显示 null。未使用外部特征缓存。

### 本机结果

Apple M1 Pro，macOS arm64，Rust 1.99.0，Release，4 个工作线程，默认候选预算 64，随机种子 42。下表列出每个版本各轮耗时和峰值内存的中位数。10 万张用 3 轮，其余用 5 轮。

| 用例 | 基线 ms | 新版 ms | 基线 MiB | 新版 MiB |
|---|---:|---:|---:|---:|
| 1 万张 visual | 300.2 | 297.3 | 78.9 | 42.2 |
| 1 万张 similar | 302.9 | 253.7 | 84.3 | 47.1 |
| 1 万张特征导出 | 244.8 | 207.0 | 40.1 | 33.1 |
| 48 张 1024×1024 PNG 特征导出 | 258.7 | 198.8 | 25.7 | 23.5 |
| Maps Assets.car 精确扫描并写 HTML | 192.5 | 112.5 | 70.5 | 65.2 |
| 10 万张 visual | 4226.3 | 2497.6 | 721.4 | 354.2 |
| 10 万张 similar | 5601.6 | 5072.4 | 781.0 | 402.5 |
| 10 万张特征导出 | 8320.5 | 4103.6 | 339.3 | 251.6 |

10 万张复测期间机器负载升高，时间波动明显。作为对照，在调整 JSONL 导出并行度之前，同一套扫描代码另一次 3 轮测试中，visual 从 3130.5 ms 降至 2585.8 ms，峰值从 722.5 降至 354.3 MiB。similar 从 3200.5 ms 降至 2532.4 ms，峰值从 780.5 降至 414.0 MiB。两次都观察到扫描峰值内存接近减半。耗时变化只代表本机这批输入，不宜据此推算固定加速倍数。

新旧版本的 JSON、特征 JSONL、HTML 均逐字节一致。Maps 样本共 189 个分组，报告只需 1 个预览。10 万张图标实际评分 5,355,920 对，visual 找到全部 25,000 对跨密度图标，similar 找到 149,995 / 150,000 对同款，漏掉的 5 对均为角标与换色的组合。两种模式跨图标误报均为 0。另用 accuracy.py 穷举不同底板样本，90 对同款全部命中，1,215 对不同图标均未误报。
