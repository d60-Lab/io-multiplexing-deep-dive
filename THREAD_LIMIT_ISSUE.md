# 线程限制问题 - Blocking 模型的根本缺陷

## 问题描述

运行 `01_blocking` 服务器时遇到：

```
thread 'main' panicked at .../thread/mod.rs:729:29:
failed to spawn thread: Os { code: 35, kind: WouldBlock, message: "Resource temporarily unavailable" }
```

## 根本原因

### Blocking (Thread-per-Connection) 模型的限制

```rust
// 01_blocking.rs - 每个连接一个线程
loop {
    let (stream, addr) = listener.accept()?;
    thread::spawn(move || {  // ❌ 每个连接创建一个线程
        handle_client(stream);
    });
}
```

### 系统限制（macOS）

```bash
$ sysctl kern.maxprocperuid
kern.maxprocperuid: 6000  # 每用户最多 6000 个进程/线程

$ ulimit -u
6000
```

### 计算

- 10000 个连接 = 10000 个线程
- 6000 个线程限制 < 10000
- **无法满足！**

## 为什么这是个根本性问题

### 1. 内存消耗

每个线程占用：
- **栈空间**：2-8 MB（默认）
- **内核数据结构**：~8 KB
- **上下文切换开销**

计算：
```
1000 个连接 = 1000 个线程
1000 × 2MB = 2GB 内存（仅栈空间！）
10000 个连接 = 20GB 内存 ❌ 不可接受
```

### 2. 上下文切换开销

- 10000 个线程在少数 CPU 核心上运行
- 大量的上下文切换
- CPU 时间浪费在调度上

### 3. 系统限制

即使提高限制：
```bash
# 即使提高到最大值
sudo sysctl -w kern.maxprocperuid=10000
```

性能也会极差：
- ✗ 内存耗尽
- ✗ CPU 在调度上浪费
- ✗ 创建/销毁线程开销大

## 解决方案：IO 多路复用

这正是 **C10K 问题**的核心，也是 IO 多路复用存在的原因！

### 方案对比

| 模型 | 并发方式 | 线程数 | 10K 连接 | 性能 |
|------|---------|--------|----------|------|
| Blocking | 每连接一线程 | = 连接数 | 10000 线程 ❌ | 差 |
| Select | IO 多路复用 | 1 | 1 线程 ✓ | 中 |
| Poll | IO 多路复用 | 1 | 1 线程 ✓ | 中 |
| Kqueue | IO 多路复用 | 1 | 1 线程 ✓ | 优 |
| Tokio | 协程 | CPU 核心数 | 4-8 线程 ✓ | 优 |

### 推荐的测试方式

对于 blocking 模型，**不要**测试 10000 连接，使用更合理的数字：

```bash
# ✓ Blocking: 测试 100-500 连接
./target/release/client --port 8080 --connections 100 --duration 10

# ✓ Select/Poll: 测试 1000 连接
./target/release/client --port 8081 --connections 1000 --duration 10

# ✓ Kqueue/Tokio: 测试 10000 连接
./target/release/client --port 8083 --connections 10000 --duration 10
```

## 基准测试建议

修改 `scripts/benchmark.sh` 中的连接数配置：

```bash
# 根据不同模型使用不同的连接数
declare -A SERVER_CONNECTIONS

# Blocking: 最多 500 连接
SERVER_CONNECTIONS["01_blocking"]="10 50 100 500"

# Select: 受 FD_SETSIZE 限制（通常 1024）
SERVER_CONNECTIONS["02_select"]="10 50 100 500 1000"

# Poll/Kqueue/Tokio: 可以测试更高并发
SERVER_CONNECTIONS["03_poll"]="10 50 100 500 1000 5000 10000"
SERVER_CONNECTIONS["04_epoll_kqueue"]="10 50 100 500 1000 5000 10000"
SERVER_CONNECTIONS["05_async_tokio"]="10 50 100 500 1000 5000 10000"
```

## C10K 问题

这个错误完美展示了 **C10K 问题**：

> 如何在单台服务器上处理 10000 个并发连接？

**历史答案**：

1. **1990s**: Thread-per-connection
   - ❌ 无法扩展到 10K
   - ❌ 内存/线程限制

2. **2000s**: Select/Poll
   - ✓ 可以处理 10K
   - ⚠ O(n) 复杂度，性能一般

3. **2010s**: Epoll/Kqueue
   - ✓ 可以处理 100K+
   - ✓ O(1) 复杂度

4. **2020s**: Async/Await
   - ✓ 可以处理百万级
   - ✓ 高性能 + 易用性

## 验证

测试 blocking 模型的合理限制：

```bash
$ ulimit -n 20480
$ ./target/release/01_blocking --port 8080 &
$ ./target/release/client --port 8080 --connections 500 --duration 10

✓ 成功
```

测试超出限制：

```bash
$ ./target/release/client --port 8080 --connections 10000 --duration 10

❌ failed to spawn thread: Resource temporarily unavailable
（预期行为 - 这就是为什么需要 IO 多路复用！）
```

## 关键教训

**Blocking 模型的限制不是 bug，而是设计特征**：

- Thread-per-connection 在低并发下简单有效
- 在高并发下根本无法工作
- 这就是 IO 多路复用和异步 IO 存在的原因

你的实验完美地展示了这个问题！🎯
