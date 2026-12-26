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
- [规模测试](../bench/scale.py) 在临时目录生成打乱顺序的 2,500 组图标，共 10,000 张不同像素的 PNG。检查候选上限和跨分辨率、角标、换色的已知配对召回，报告不同图标之间的误报及包含进程启动、扫描、输出的耗时。支持 --seed、--families、--jobs、--candidates。临时 APK 和报告自动删除。
- [算法 benchmark](../bench/run.py) 需要 Python 3.11+。固定特征、阈值、线程环境，默认预热 2 轮、正式运行 12 轮。每组随机起始顺序后轮换，串行启动独立进程。algorithm 从 JSON 解析后开始，含 Base64 解码、建索引和配对。process 还包含启动、输入解析和输出。两项均报告原始样本、中位数和 P95，不含原图解码和特征提取。
- [配置](../bench/config.toml) 中 commands 可注册任何可执行命令，包括 [Python 参考实现](../bench/reference.py)。框架追加按 pixel_hash 去重的 JSONL 路径和阈值，命令返回 `{"ns":12345,"pairs":[[0,1]]}`。行号从 0 开始。严格模式逐对核对，不同检索策略可设 require_equal=false 查看相对首个算法的集合差异。每种算法跨轮结果仍须一致。不要在万张规模下直接运行穷举基准。
