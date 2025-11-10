/// Select 多路复用模型
///
/// ## 原理
/// select 是最早的 IO 多路复用机制：
/// - 单线程监控多个文件描述符
/// - 通过 fd_set 位图表示要监控的 fd
/// - select 调用阻塞，直到有 fd 就绪
/// - 返回后需要遍历所有 fd 检查哪些就绪
///
/// ## 优点
/// - 单线程可以处理多个连接
/// - 跨平台（POSIX 标准）
/// - 没有线程开销和上下文切换
///
/// ## 缺点
/// - fd_set 大小固定（通常 1024）
/// - O(n) 复杂度：每次都要遍历所有 fd
/// - 需要在用户态和内核态之间拷贝 fd_set
/// - 不适合高并发场景
///
/// ## 性能瓶颈
/// - 最大连接数受限（FD_SETSIZE = 1024）
/// - 线性扫描所有 fd
/// - 每次调用都要重新设置 fd_set
use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::io::{AsRawFd, RawFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use clap::Parser;
use io_multiplexing::common::{set_nonblocking, DEFAULT_PORT};

// POSIX select 接口
use libc::{fd_set, select, timeval, FD_ISSET, FD_SET, FD_SETSIZE, FD_ZERO};

const MAX_CONNECTIONS: usize = 1024; // FD_SETSIZE 限制
const MAX_FD_VALUE: RawFd = FD_SETSIZE as RawFd - 1; // fd 值不能超过这个

#[derive(Parser, Debug)]
#[command(name = "02_select")]
#[command(about = "Select 多路复用模型")]
struct Args {
    /// 监听端口
    #[arg(short, long, default_value_t = DEFAULT_PORT)]
    port: u16,

    /// 是否显示详细日志
    #[arg(short, long)]
    verbose: bool,
}

fn main() -> std::io::Result<()> {
    let args = Args::parse();

    println!("==============================================");
    println!("  Select 多路复用模型");
    println!("  模式: 单线程 + select()");
    println!("==============================================");
    println!();
    println!("监听端口: {}", args.port);
    println!("最大连接数: {} (FD_SETSIZE 限制)", MAX_CONNECTIONS);
    println!();

    let addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&addr)?;
    let listener_fd = listener.as_raw_fd();

    // 设置为非阻塞
    set_nonblocking(listener_fd, true)?;

    println!("✓ 服务器启动成功: {}", addr);
    println!("等待客户端连接...\n");

    // 统计信息
    let total_connections = Arc::new(AtomicU64::new(0));
    let total_requests = Arc::new(AtomicU64::new(0));

    // 定期打印统计信息
    let stats_connections = Arc::clone(&total_connections);
    let stats_requests = Arc::clone(&total_requests);

    thread::spawn(move || {
        let start = std::time::Instant::now();
        loop {
            thread::sleep(Duration::from_secs(5));
            let elapsed = start.elapsed().as_secs();
            let total = stats_connections.load(Ordering::Relaxed);
            let requests = stats_requests.load(Ordering::Relaxed);
            let qps = if elapsed > 0 { requests / elapsed } else { 0 };

            println!(
                "[{}s] 总连接: {}, 总请求: {}, QPS: {}",
                elapsed, total, requests, qps
            );
        }
    });

    // 维护所有客户端连接
    let mut clients: HashMap<RawFd, ClientState> = HashMap::new();

    // 主事件循环
    loop {
        // 准备 fd_set
        let mut read_fds: fd_set = unsafe { std::mem::zeroed() };
        unsafe { FD_ZERO(&mut read_fds) };

        // 添加 listener
        unsafe { FD_SET(listener_fd, &mut read_fds) };
        let mut max_fd = listener_fd;

        // 添加所有客户端（跳过超出范围的 fd）
        for &fd in clients.keys() {
            if fd <= MAX_FD_VALUE {
                unsafe { FD_SET(fd, &mut read_fds) };
                if fd > max_fd {
                    max_fd = fd;
                }
            }
        }

        // 检查连接数限制
        if clients.len() >= MAX_CONNECTIONS - 1 {
            if args.verbose {
                println!("⚠ 达到最大连接数限制: {}", MAX_CONNECTIONS);
            }
        }

        // 调用 select（100ms 超时）
        let mut timeout = timeval {
            tv_sec: 0,
            tv_usec: 100_000,
        };

        let ret = unsafe {
            select(
                max_fd + 1,
                &mut read_fds,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut timeout,
            )
        };

        if ret < 0 {
            let err = io::Error::last_os_error();
            if err.kind() != io::ErrorKind::Interrupted {
                return Err(err);
            }
            continue;
        }

        if ret == 0 {
            // 超时，继续下一轮
            continue;
        }

        // 检查 listener 是否就绪（有新连接）
        if unsafe { FD_ISSET(listener_fd, &read_fds) } {
            // 接受所有等待的连接
            loop {
                match listener.accept() {
                    Ok((stream, addr)) => {
                        let fd = stream.as_raw_fd();

                        // 检查 fd 值是否超出 select 限制
                        if fd > MAX_FD_VALUE {
                            eprintln!(
                                "⚠ [fd {}] FD 值超出 select 限制 ({}), 拒绝连接: {}",
                                fd, MAX_FD_VALUE, addr
                            );
                            drop(stream); // 立即关闭连接
                            continue;
                        }

                        set_nonblocking(fd, true)?;

                        total_connections.fetch_add(1, Ordering::Relaxed);

                        if args.verbose {
                            println!("  [fd {}] 新连接: {}", fd, addr);
                        }

                        clients.insert(fd, ClientState::new(stream));
                    }
                    Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                        break; // 没有更多连接了
                    }
                    Err(e) => {
                        eprintln!("接受连接错误: {}", e);
                        break;
                    }
                }
            }
        }

        // 检查哪些客户端就绪
        let client_fds: Vec<RawFd> = clients.keys().copied().collect();
        for fd in client_fds {
            if unsafe { FD_ISSET(fd, &read_fds) } {
                // 处理客户端数据
                let should_close = match clients.get_mut(&fd) {
                    Some(client) => {
                        match handle_client_data(client, &total_requests, args.verbose) {
                            Ok(false) => false, // 继续保持连接
                            Ok(true) => true,   // 客户端断开
                            Err(e) => {
                                if args.verbose {
                                    eprintln!("  [fd {}] 错误: {}", fd, e);
                                }
                                true
                            }
                        }
                    }
                    None => false,
                };

                if should_close {
                    clients.remove(&fd);
                    if args.verbose {
                        println!("  [fd {}] 连接关闭", fd);
                    }
                }
            }
        }
    }
}

/// 客户端状态
struct ClientState {
    stream: TcpStream,
    buffer: Vec<u8>,
    line: String,
}

impl ClientState {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            buffer: Vec::with_capacity(8192),
            line: String::with_capacity(1024),
        }
    }
}

/// 处理客户端数据
/// 返回 Ok(true) 表示连接应该关闭
fn handle_client_data(
    client: &mut ClientState,
    requests: &Arc<AtomicU64>,
    _verbose: bool,
) -> io::Result<bool> {
    use std::io::Read;

    let mut buf = [0u8; 8192];

    loop {
        match client.stream.read(&mut buf) {
            Ok(0) => {
                // EOF - 客户端关闭连接
                return Ok(true);
            }
            Ok(n) => {
                // 逐字节处理，遇到换行符就回显
                for &byte in &buf[..n] {
                    if byte == b'\n' {
                        client.line.push('\n');
                        // Echo back
                        client.stream.write_all(client.line.as_bytes())?;
                        client.stream.flush()?;
                        requests.fetch_add(1, Ordering::Relaxed);
                        client.line.clear();
                    } else {
                        client.line.push(byte as char);
                    }
                }
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                // 没有更多数据了
                return Ok(false);
            }
            Err(e) => {
                return Err(e);
            }
        }
    }
}
