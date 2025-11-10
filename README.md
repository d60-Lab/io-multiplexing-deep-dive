# IO 多路复用深度剖析

> 用 Rust 实现并对比五种 IO 模型，深入理解 C10K 问题的解决方案

**GitHub**: https://github.com/d60-Lab/io-multiplexing-deep-dive

```bash
git clone git@github.com:d60-Lab/io-multiplexing-deep-dive.git
cd io-multiplexing-deep-dive
```

## 项目简介

本项目通过 Rust 实现了 IO 多路复用技术演进中的五个关键阶段：

1. **Blocking IO** - 每连接一个线程（传统模型）
2. **Select** - 位图轮询（早期多路复用）
3. **Poll** - 数组轮询（改进的多路复用）
4. **Epoll/Kqueue** - 事件驱动（现代高性能）
5. **Async/Await (Tokio)** - 协程异步（现代最佳实践）

通过实际性能测试，帮你理解：
- 为什么会有 C10K 问题？
- 每种技术的性能瓶颈在哪里？
- 为什么 Kqueue/Epoll 能解决 C10K？
- Async/Await 的优势是什么？

## 项目结构

```
io-multiplexing-deep-dive/
├── src/
│   ├── lib.rs                      # 库入口
│   ├── common/                     # 共享模块
│   │   ├── mod.rs
│   │   ├── protocol.rs             # 统一的测试协议
│   │   └── metrics.rs              # 性能指标收集
│   └── bin/
│       ├── 01_blocking.rs          # 阻塞 IO 实现
│       ├── 02_select.rs            # Select 实现
│       ├── 03_poll.rs              # Poll 实现
│       ├── 04_epoll_kqueue.rs      # Epoll/Kqueue 实现
│       ├── 05_async_tokio.rs       # Tokio 异步实现
│       └── client.rs               # 统一压测客户端
├── scripts/
│   └── benchmark.sh                # 自动化测试脚本
├── docs/
│   └── theory.md                   # 详细原理文档
├── results/                        # 测试结果输出
├── Cargo.toml
└── README.md
```

## 快速开始

### 1. 克隆项目

```bash
git clone git@github.com:d60-Lab/io-multiplexing-deep-dive.git
cd io-multiplexing-deep-dive
```

### 2. 安装依赖

```bash
# Rust 工具链（如果还没安装）
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# macOS 需要的工具
brew install jq  # 用于解析 JSON 结果

# 提高文件描述符限制（重要！）
ulimit -n 10240
```

### 3. 编译项目

```bash
# 性能测试版本（推荐）
cargo build --release

# 验证编译成功
ls -lh target/release/ | grep -E "(01_blocking|02_select|03_poll|04_epoll_kqueue|05_async_tokio|client)$"
```

### 3. 运行单个服务器

```bash
# 运行阻塞 IO 服务器
cargo run --release --bin 01_blocking -- --port 8080

# 运行 Kqueue 服务器
cargo run --release --bin 04_epoll_kqueue -- --port 8080 --verbose

# 运行 Tokio 服务器
cargo run --release --bin 05_async_tokio --features async-runtime -- --port 8080
```

### 4. 运行压测客户端

```bash
# 单独测试某个服务器
cargo run --release --bin client -- \
  --host 127.0.0.1 \
  --port 8080 \
  --connections 100 \
  --duration 30 \
  --latency \
  --output results/test.json \
  --server-type "blocking"
```

### 5. 复现本项目的测试结果

```bash
# 确保提高了文件描述符限制
ulimit -n 10240

# 运行完整的性能对比测试（约 12 分钟）
cd scripts
./benchmark.sh

# 测试完成后查看汇总报告
cat ../results/summary_*.txt

# 查看详细的 JSON 数据
ls -lh ../results/*.json
```

**预期输出**：
```
==============================================
  IO 多路复用性能对比汇总
==============================================

QPS 对比 (req/s)
----------------------------------------
模型                       10c         50c        100c        500c       1000c
----------------------------------------
01_blocking               155K        151K        146K        126K         N/A
02_select                 154K        151K        146K        125K        99K
03_poll                   153K        154K        153K        156K       155K
04_epoll_kqueue           151K        153K        154K        156K       157K
05_async_tokio            157K        165K        165K        167K       167K
```

**注意**：
- 实际结果会因硬件配置而异
- Apple Silicon 可能获得更好的性能
- Intel Mac 的结果可能略低 10-20%
- Linux 系统使用 epoll，性能类似 kqueue

## 实际性能测试结果

> 测试环境：macOS (Apple Silicon), Rust 1.83, 测试时长 30s

### QPS（每秒请求数）

| 模型            | 10 并发 | 50 并发 | 100 并发 | 500 并发 | 1000 并发 |
|-----------------|---------|---------|----------|----------|-----------|
| 01_blocking     | 155K    | 151K    | 146K     | 126K     | ❌ 线程限制 |
| 02_select       | 154K    | 151K    | 146K     | 125K     | 99K       |
| 03_poll         | 153K    | 154K    | 153K     | 156K     | 155K      |
| 04_epoll_kqueue | 151K    | 153K    | 154K     | 156K     | **157K**  |
| 05_async_tokio  | 157K    | 165K    | 165K     | 167K     | **167K**  |

### P99 延迟（毫秒）

| 模型            | 10 并发 | 50 并发 | 100 并发 | 500 并发 | 1000 并发 |
|-----------------|---------|---------|----------|----------|-----------|
| 01_blocking     | 0.12    | 0.15    | 0.16     | 0.25     | N/A       |
| 02_select       | 0.12    | 0.16    | 0.16     | 0.25     | 0.40      |
| 03_poll         | 0.12    | 0.11    | 0.11     | 0.12     | **0.12**  |
| 04_epoll_kqueue | 0.12    | 0.12    | 0.12     | 0.12     | **0.12**  |
| 05_async_tokio  | **0.10**| 0.12    | 0.12     | 0.12     | 0.13      |

### 关键发现

#### 1. **Blocking IO** - 线程模型的极限
- ✅ 低并发性能优秀（155K QPS @ 10 连接）
- ⚠️ 性能随并发数下降：155K → 126K（下降 19%）
- ❌ 无法支持 1000+ 并发（线程限制 6000）
- **适用场景**：低并发、简单应用

#### 2. **Select** - 经典但受限
- ⚠️ 性能随并发数显著下降：154K → 99K（下降 36%）
- ⚠️ 延迟恶化：0.12ms → 0.40ms
- ❌ FD_SETSIZE 限制（通常 1024）
- **瓶颈**：O(n) 扫描 + fd_set 拷贝
- **适用场景**：仅做学习，不推荐生产使用

#### 3. **Poll** - 出乎意料的稳定！
- ✅ **性能稳定**：153K-156K QPS（波动仅 2%）
- ✅ **延迟极优**：P99 始终保持 0.11-0.12ms
- ✅ 无 fd 数量限制
- **意外发现**：比预期好得多，可能归功于：
  - 现代 CPU 分支预测
  - L1/L2 缓存优化
  - 轮询效率提升
- **适用场景**：中等并发（< 5000 连接）

#### 4. **Kqueue** - 稳定的高性能
- ✅ 性能随并发提升：151K → 157K（提升 4%）
- ✅ 延迟极其稳定：始终 0.12ms
- ✅ O(1) 事件通知
- **特点**：可预测的性能曲线
- **适用场景**：高并发服务器（10K+ 连接）

#### 5. **Tokio** - 绝对王者
- 🏆 **最高吞吐**：157K → 167K（持续提升）
- 🏆 **最低延迟**：P99 = 0.10ms（10 并发）
- ✅ 协程开销极低
- ✅ Work-stealing 调度器
- **优势**：性能 + 开发效率
- **适用场景**：所有生产环境（首选！）

### 反直觉的结果

#### Poll 性能为何如此好？

传统认为 Poll 是 O(n) 扫描，性能应该差。但实际测试显示：

1. **现代优化**：
   - CPU 分支预测准确率 > 95%
   - 顺序扫描对缓存友好
   - 编译器优化（循环展开、SIMD）

2. **测试场景**：
   - Echo 协议简单，IO 密集
   - 所有连接都"热"（活跃）
   - 扫描成本被 IO 收益掩盖

3. **结论**：
   - 中等并发下（< 5000），Poll 完全够用
   - 真实场景（大量空闲连接）可能不同

#### Blocking 为何在低并发下如此快？

- **零抽象开销**：直接系统调用
- **零上下文切换**：10 个线程，调度成本低
- **简单即美**：代码路径最短

#### Select 在高并发下为何崩溃？

- FD_SETSIZE 硬限制（1024）
- 每次调用需要拷贝 fd_set（128 字节）
- 1000 连接时开始显著下降

### 实战建议

| 场景 | 推荐方案 | 原因 |
|------|---------|------|
| 新项目 | **Tokio** | 性能最优 + 生态成熟 |
| 低并发（< 100） | Blocking/Poll | 简单够用 |
| 中等并发（100-5000） | Poll/Kqueue | 性能稳定 |
| 高并发（5000+） | **Kqueue/Tokio** | 唯一选择 |
| 学习研究 | 全部尝试 | 理解演进 |
| 嵌入式系统 | Poll | 简单可控 |

## 核心技术原理

### C10K 问题

**问题**：如何让服务器支持 10,000 个并发连接？

**传统模型的瓶颈**：
```
1000 个连接 = 1000 个线程
1000 个线程 × 2 MB 栈 = 2 GB 内存
大量线程 → 上下文切换开销 → CPU 瓶颈
```

### 技术演进

```
时间线 | 技术      | 复杂度 | 并发能力  
-------|----------|--------|----------
1980s  | Blocking | O(1)   | < 100    
1990s  | select   | O(n)   | < 1024   
1997   | poll     | O(n)   | > 1024   
1999   | epoll    | O(1)   | > 100K   
2000   | kqueue   | O(1)   | > 100K   
2020s  | async    | O(1)   | > 1M     
```

### 关键突破：从 O(n) 到 O(1)

**Select/Poll（轮询模型）**：
```rust
// 每次都要扫描所有 fd
for fd in all_fds {  // O(n)
    if is_ready(fd) {
        handle(fd);
    }
}
```

**Kqueue/Epoll（事件通知）**：
```rust
// 内核只返回就绪的 fd
let ready_fds = kqueue.wait();  // O(1)
for fd in ready_fds {  // O(m), m << n
    handle(fd);
}
```

### Tokio：协程 + 事件循环

```
用户态协程：
- 1000 连接 = 1000 协程
- 内存：~10 MB（vs 线程的 2 GB）
- 调度：用户态（vs 内核态）

底层 IO：
- 基于 epoll/kqueue
- Work-stealing 多线程
- 零成本抽象
```

## 详细文档

- **[原理详解](docs/theory.md)** - 深入解析每种技术的原理、瓶颈和优化
- 包含：
  - C10K 问题的深度分析
  - 五种模型的系统调用流程
  - 内存模型和性能瓶颈
  - 内核数据结构解析
  - 实战选型建议

## 命令行参数

### 服务器通用参数

```bash
--port <PORT>      # 监听端口（默认 8080）
--verbose          # 显示详细日志
```

### 客户端参数

```bash
--host <HOST>              # 服务器地址（默认 127.0.0.1）
--port <PORT>              # 服务器端口（默认 8080）
--connections <N>          # 并发连接数（默认 100）
--duration <SECONDS>       # 测试时长（默认 30）
--rate <REQ/S>             # 每连接请求速率（0=无限制）
--latency                  # 收集延迟统计
--output <FILE>            # 输出 JSON 报告
--server-type <NAME>       # 服务器类型标识
```

## 示例场景

### 场景 1：快速对比

```bash
# 终端 1：启动 Blocking 服务器
cargo run --release --bin 01_blocking -- --port 8081

# 终端 2：启动 Tokio 服务器
cargo run --release --bin 05_async_tokio --features async-runtime -- --port 8085

# 终端 3：测试 Blocking（100 并发）
cargo run --release --bin client -- --port 8081 --connections 100 --duration 10

# 终端 4：测试 Tokio（100 并发）
cargo run --release --bin client -- --port 8085 --connections 100 --duration 10
```

### 场景 2：压力测试

```bash
# 测试 Kqueue 的极限
cargo run --release --bin 04_epoll_kqueue -- --port 8084 &

# 逐步增加并发
for c in 100 500 1000 5000 10000; do
    echo "Testing $c connections..."
    cargo run --release --bin client -- \
        --port 8084 \
        --connections $c \
        --duration 30 \
        --output "results/kqueue_c${c}.json"
done
```

### 场景 3：延迟分析

```bash
# 收集详细的延迟分布
cargo run --release --bin client -- \
    --port 8080 \
    --connections 1000 \
    --duration 60 \
    --latency \
    --output results/latency_analysis.json
```

## 学习路径

### 初级：理解基本概念

1. 阅读 `01_blocking.rs` - 最简单的模型
2. 运行并观察资源消耗：`top` / `htop`
3. 理解为什么线程不能无限增加

### 中级：理解 IO 多路复用

1. 对比 `02_select.rs` 和 `03_poll.rs`
2. 理解 O(n) 扫描的开销
3. 观察 FD_SETSIZE 限制

### 高级：理解事件驱动

1. 深入 `04_epoll_kqueue.rs`
2. 理解事件注册和通知机制
3. 对比性能提升

### 专家：理解异步编程

1. 学习 `05_async_tokio.rs`
2. 理解协程和状态机
3. 理解零成本抽象

## 常见问题

### Q: 为什么 macOS 上使用 kqueue 而不是 epoll？

A: Epoll 是 Linux 特有的，macOS/BSD 使用 kqueue。它们原理类似，都是 O(1) 的事件驱动模型。

### Q: 实际生产环境应该用哪个？

A: **强烈推荐 Tokio**。它：
- 性能最好
- 生态最成熟
- 开发效率高
- 内存效率高

### Q: 什么时候需要手写 kqueue/epoll？

A: 仅在以下场景：
- 开发底层网络框架
- 极致性能优化
- 学习和研究

### Q: 为什么测试结果和预期不同？

A: 性能受多种因素影响：
- 硬件（CPU、内存、网络）
- 操作系统版本和配置
- 系统负载
- 网络延迟

### Q: 如何提高测试准确性？

1. 关闭其他应用程序
2. 多次测试取平均值
3. 增加测试时长
4. 使用 release 编译

## 贡献

欢迎提交 Issue 和 Pull Request！

特别欢迎：
- 添加 Linux epoll 实现
- 添加 io_uring 实现
- 优化性能
- 改进文档

## 许可证

MIT License

## 参考资料

- [The C10K Problem](http://www.kegel.com/c10k.html)
- [Tokio Documentation](https://tokio.rs/)
- [Kqueue Paper](https://people.freebsd.org/~jlemon/papers/kqueue.pdf)
- [Rust Async Book](https://rust-lang.github.io/async-book/)

---

**开始探索 IO 多路复用的奥秘吧！** 🚀
