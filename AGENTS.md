# 开发约定

- 面向 macOS、Linux 和 Windows CI，使用 Rust stable。核心逻辑放在库中，CLI 负责参数与输出。
- 性能优先。先按路径过滤，再读取数据。按文件摘要复用解码结果，批量访问外部缓存，避免保存全量原图和重复配对。
- 修改特征算法或序列化格式时同步更新缓存版本和 README。测试优先覆盖透明图标、不同密度、换色、角标和不同编码。
- 仅处理可信内网产物和缓存。避免针对恶意输入增加防御逻辑，保留正常 I/O 错误和解码失败的可见性。
- 提交前运行 cargo fmt --check、cargo clippy --all-targets -- -D warnings 和 cargo test --locked。
- 默认索引的候选数必须有上限。修改候选或评分逻辑后，运行 python3 bench/scale.py，并核对已知样本召回和跨图标误报。大规模样本仅在临时目录生成。
- Python CI 驱动仅依赖标准库。构建 release 后执行 PYTHONPATH=python:examples:bench PICKIN_BIN=target/release/pickin python3 tests/ci.py。
