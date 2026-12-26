# 外部特征缓存 API

缓存保存每个文件的图像特征。命中后可省去该文件的图片解码和特征提取。工具仍会读取文件计算 SHA-256，再用当前扫描参数比较图片。调整阈值或候选数量可以继续使用原缓存。

## 选哪种接入方式

| 调用方式 | 一次扫描启动多少个缓存进程 | 连接能复用多久 |
|---|---:|---|
| Python `scan(..., cache=cache)` | 0 | 缓存对象由 CI 持有，多次 scan、diff、features 都能共用 |
| CLI `--cache-worker` | 1 | 同一次扫描的所有输入和批次。扫描结束后退出 |
| CLI `--cache-command` | 每次批量查询启动 1 个 | 只读，无法跨批次复用进程 |

`exact` 不访问特征缓存。Python 驱动每次扫描仍会启动一个 Rust CLI 进程。若 CI 本来就在 Python 中运行，建议把缓存对象建在构建循环外。需要跨多个命令复用连接时，也可以让 worker 连接已有的本地服务。

## Python CI 接入

从项目根目录执行以下环境设置。示例只用标准库。

```sh
cargo build --release --locked
export PATH="$PWD/target/release:$PATH"
export PYTHONPATH="$PWD/python:$PWD/examples"
```

任意 Python 对象都可以用作缓存。只需实现 `get_many`，写入方法可选。这个例子可以直接运行，也可以将字典换成内部 SDK、Redis 或数据库。

```python
from pickin import scan

class MemoryCache:
    def __init__(self):
        self.rows = {}

    def get_many(self, version, hashes):
        return {h: self.rows[version, h] for h in hashes if (version, h) in self.rows}

    def put_many(self, version, features):
        for h, feature in features.items():
            self.rows[version, h] = feature

cache = MemoryCache()
for path in ["old.apk", "new.apk"]:
    result = scan(path, cache=cache)
    print(path, result["cache_hits"], result["extractions"])
```

- 每批最多处理 128 个普通文件。仅向缓存查询此前未见的 SHA-256，重复内容不会再次查询。不同包可分开成批。
- `get_many(version, hashes)` 收到版本字符串和摘要列表，返回字典 `{摘要: 特征对象}`。部分命中只返回命中项，全未命中返回 `{}`。
- 未命中的文件在本地计算。只有计算成功的新增特征才传给 `put_many(version, features)`，其中 features 同样是字典。省略该方法可实现只读缓存。
- 缓存键使用 `(version, sha256)`。当前版本为 `rgba16-edges-v1`。特征对象含整数 width、height，字符串 pixel_hash、thumbnail、edges。thumbnail 为 Base64 编码的 16×16 RGBA 数据，edges 为 Base64 编码的 680 字节数据。建议原样存取，不跨版本复用。

## HTTP 示例与自定义 Header

[HttpCache](../examples/http_worker.py) 向指定 URL 发送 JSON POST，在对象初始化时创建一个 HTTP 或 HTTPS 连接对象，服务器允许长连接时可复用 TCP 连接。默认超时 10 秒。服务端应返回 2xx 和 JSON 对象，支持 HTTP/1.1 长连接并正确标明响应长度。

```python
import os
from pickin import scan
from http_worker import HttpCache

def headers(body):
    # body 是本次实际发送的 bytes。在这里调用内部签名 SDK 或刷新令牌。
    return {"Authorization": "Bearer " + os.environ["IMAGE_CACHE_TOKEN"],
            "X-Project": "mobile", "X-Body-Size": str(len(body))}

cache = HttpCache(os.environ["IMAGE_CACHE_URL"], headers=headers, timeout=5)
try:
    for path in ["old.apk", "new.apk"]:
        report = scan(path, level="similar", cache=cache)
        print(report["cache_hits"])
finally:
    cache.close()
```

固定请求头可直接传 `headers={"X-Project": "mobile"}`。若已有服务使用不同的 URL、请求体或响应格式，直接实现上述两个 Python 方法即可。CI 可自行决定服务异常时是否回退到本地计算，示例默认让错误显式中止扫描。

### 服务端请求与响应

示例用 H 代替实际 64 位十六进制文件摘要，省略号代替二进制数据的编码。查询和写入都使用同一 URL，通过 op 区分。

查询请求

```json
{"op":"get","version":"rgba16-edges-v1","hashes":["H"]}
```

命中响应，未命中则返回 `{}`

```json
{"H":{"width":24,"height":24,"pixel_hash":"…","thumbnail":"…","edges":"…"}}
```

写入请求，写入成功返回 `{}`

```json
{"op":"put","version":"rgba16-edges-v1","features":{"H":{"width":24,"height":24,"pixel_hash":"…","thumbnail":"…","edges":"…"}}}
```

每批读写同步等待响应。对于 1 万张不同文件，单个普通 ZIP 约需 79 次查询，全未命中还需最多 79 次写入。如果一次往返 10 ms，仅等待网络就可能多花约 1.58 秒。长连接可减少握手开销，无法消除请求延迟。可用 [SQLite 示例](../examples/sqlite_cache.py) 做本地缓存，再按需访问远端。

## 从 CLI 启动 worker

先按上文设置 PYTHONPATH，并在 CI 环境中设好 IMAGE_CACHE_URL 和可选的 IMAGE_CACHE_TOKEN。后者自动转为 Bearer 请求头。将以下内容保存为 `worker.toml`，运行 `pickin -c worker.toml`。

```toml
inputs = ["app.apk"]
cache_worker = ["python3", "examples/http_worker.py"]
output = "report.json"
```

等效命令为 `pickin scan app.apk --cache-worker python3 --cache-worker examples/http_worker.py -o report.json`。重复参数用于构造同一条命令。需要自定义请求头时，可以在自己的脚本里实例化上面的 HttpCache，再用 `from pickin import serve` 和 `serve(cache)` 处理请求。

任何语言都能实现 worker。stdin 每行一个上述 JSON 请求，stdout 每行一个响应并立即 flush，日志写到 stderr。读到 EOF 退出。worker 不会按批次重新启动。Python 的 `cache=` 使用同样的消息，通过 `--cache-stdio` 由父进程回答。自行实现父进程时指定 `-o report.json`，把最终报告和协议消息分开。

旧接口 `cache_command` 接收命令行参数 `程序 版本 摘要1 摘要2 ...`，stdout 每个命中一行 `{"version":"…","sha256":"…","feature":{...}}`，参见[只读示例](../examples/http_cache.py)。优先级为 stdio、worker、command。显式 CLI 参数 `--cache-command` 会取消配置文件里的 worker。
