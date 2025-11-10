# 文件描述符限制问题解决方案

## 问题描述

在运行高并发测试时遇到 "Too many open files (os error 24)" 错误：

```
客户端 1428 错误: Too many open files (os error 24)
```

## 根本原因

这个问题有**两个层面**的原因：

### 1. 系统层面：fd 限制太低

macOS 默认的文件描述符限制通常是 256 或 2560：

```bash
$ ulimit -n
2560
```

当客户端尝试创建 10000 个并发连接时：
- 每个 TCP 连接需要 1 个文件描述符
- 10000 个连接 = 10000 个 fd
- 2560 < 10000 → 耗尽文件描述符

### 2. 代码层面：不必要的 fd 克隆（已修复）

之前的代码在使用 `BufReader` 时会克隆文件描述符：

```rust
// ❌ 旧代码（有问题）
struct ClientState {
    reader: BufReader<TcpStream>,  // 需要 try_clone()
    stream: TcpStream,
}

impl ClientState {
    fn new(stream: TcpStream) -> Self {
        Self {
            reader: BufReader::new(stream.try_clone().unwrap()),  // 克隆 fd！
            stream,
        }
    }
}
```

每个连接会使用 **2 个 fd**：
- 1 个用于 `stream`
- 1 个用于 `reader`（克隆的）
- 1000 个连接 = 2000 个 fd

## 解决方案

### 1. 提高系统 fd 限制

#### 临时提高（当前 shell 会话）

```bash
ulimit -n 20480
```

#### 永久提高（macOS）

编辑 `/etc/sysctl.conf`（可能需要创建）：

```bash
sudo vim /etc/sysctl.conf
```

添加：

```
kern.maxfiles=65536
kern.maxfilesperproc=32768
```

创建 `/Library/LaunchDaemons/limit.maxfiles.plist`：

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
  <dict>
    <key>Label</key>
    <string>limit.maxfiles</string>
    <key>ProgramArguments</key>
    <array>
      <string>launchctl</string>
      <string>limit</string>
      <string>maxfiles</string>
      <string>32768</string>
      <string>65536</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
  </dict>
</plist>
```

重启后生效。

### 2. 修复代码中的 fd 克隆（已完成）

```rust
// ✅ 新代码（已修复）
struct ClientState {
    stream: TcpStream,      // 只用一个 fd
    buffer: Vec<u8>,
    line: String,
}

impl ClientState {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,  // 不克隆！
            buffer: Vec::with_capacity(8192),
            line: String::with_capacity(1024),
        }
    }
}

fn handle_client_data(...) -> io::Result<bool> {
    use std::io::Read;
    let mut buf = [0u8; 8192];
    
    loop {
        match client.stream.read(&mut buf) {  // 直接读取
            Ok(0) => return Ok(true),
            Ok(n) => {
                // 手动解析行...
            }
            ...
        }
    }
}
```

每个连接现在只使用 **1 个 fd**！

## 修复的文件

1. ✅ `src/bin/02_select.rs` - 移除 BufReader，避免 fd 克隆
2. ✅ `src/bin/03_poll.rs` - 完全重写，避免 fd 克隆
3. ✅ `src/bin/04_epoll_kqueue.rs` - 移除 BufReader，避免 fd 克隆

## 验证

修复后的测试结果：

```bash
$ ulimit -n 20480
$ ./target/release/04_epoll_kqueue --port 8083 &
$ ./target/release/client --port 8083 --connections 1000 --duration 10

[10s] 请求: 1570558, 失败: 0, QPS: 158138, 活跃连接: 1000
✓ 成功！无错误
```

## 最佳实践

1. **避免不必要的 fd 克隆**
   - 不要使用 `stream.try_clone()` 除非真正需要
   - 使用 `&mut TcpStream` 引用而不是克隆

2. **合理设置系统限制**
   - 开发环境：`ulimit -n 20480`
   - 生产环境：根据预期连接数设置（推荐 65536+）

3. **监控 fd 使用情况**
   ```bash
   # 查看当前进程的 fd 使用
   lsof -p <PID> | wc -l
   
   # 查看系统 fd 限制
   ulimit -n
   ```

## 参考

- [macOS increase file descriptor limit](https://wilsonmar.github.io/maximum-limits/)
- [Linux file descriptor limits](https://www.kernel.org/doc/Documentation/sysctl/fs.txt)
