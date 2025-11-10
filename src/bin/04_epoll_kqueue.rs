/// Epoll(Linux) / Kqueue(macOS) 多路复用模型
///
/// ## 原理
/// 现代高性能 IO 多路复用机制：
/// - 事件驱动：内核主动通知哪些 fd 就绪
/// - O(1) 复杂度：只返回就绪的 fd
/// - 无需每次传递整个 fd 列表
/// - 支持边缘触发 (ET) 和水平触发 (LT)
///
/// ## Kqueue (macOS/BSD)
/// - 更通用的事件机制
/// - kevent 结构体描述事件
/// - 一次调用可以注册和获取事件
/// - 支持文件、网络、定时器等多种事件
///
/// ## 相比 select/poll 的巨大改进
/// - 不需要每次传递所有 fd（减少拷贝）
/// - 只返回活跃的 fd（减少遍历）
/// - 内核维护就绪队列（高效通知）
///
/// ## 性能特点
/// - 支持数十万并发连接
/// - 性能不随连接数线性下降
/// - C10K 问题的解决方案
///
/// ## 瓶颈
/// - 仍然是同步模型
/// - 单线程处理所有 IO
/// - CPU 密集型操作会阻塞事件循环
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

// macOS 使用 kqueue
#[cfg(target_os = "macos")]
use nix::sys::event::{EventFilter, EventFlag, FilterFlag, KEvent, Kqueue};

#[derive(Parser, Debug)]
#[command(name = "04_epoll_kqueue")]
#[command(about = "Epoll/Kqueue 多路复用模型 - 高性能事件驱动")]
struct Args {
    /// 监听端口
    #[arg(short, long, default_value_t = DEFAULT_PORT)]
    port: u16,

    /// 是否显示详细日志
    #[arg(short, long)]
    verbose: bool,

    /// 最大事件数
    #[arg(long, default_value_t = 1024)]
    max_events: usize,
}

#[cfg(target_os = "macos")]
fn main() -> std::io::Result<()> {
    let args = Args::parse();

    println!("==============================================");
    println!("  Kqueue 多路复用模型 (macOS)");
    println!("  模式: 单线程 + kqueue 事件驱动");
    println!("==============================================");
    println!();
    println!("监听端口: {}", args.port);
    println!("最大事件数: {}", args.max_events);
    println!("特点: O(1) 复杂度，支持海量并发");
    println!();

    let addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&addr)?;
    let listener_fd = listener.as_raw_fd();

    // 设置为非阻塞
    set_nonblocking(listener_fd, true)?;

    // 创建 kqueue
    let kq = Kqueue::new().map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

    // 注册 listener 到 kqueue
    let changelist = [KEvent::new(
        listener_fd as usize,
        EventFilter::EVFILT_READ,
        EventFlag::EV_ADD | EventFlag::EV_ENABLE,
        FilterFlag::empty(),
        0,
        0,
    )];

    kq.kevent(&changelist, &mut [], None)
        .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

    println!("✓ 服务器启动成功: {}", addr);
    println!("✓ Kqueue 初始化完成");
    println!("等待客户端连接...\n");

    // 统计信息
    let total_connections = Arc::new(AtomicU64::new(0));
    let total_requests = Arc::new(AtomicU64::new(0));
    let active_connections = Arc::new(AtomicU64::new(0));

    // 定期打印统计信息
    let stats_connections = Arc::clone(&total_connections);
    let stats_active = Arc::clone(&active_connections);
    let stats_requests = Arc::clone(&total_requests);

    thread::spawn(move || {
        let start = std::time::Instant::now();
        loop {
            thread::sleep(Duration::from_secs(5));
            let elapsed = start.elapsed().as_secs();
            let total = stats_connections.load(Ordering::Relaxed);
            let active = stats_active.load(Ordering::Relaxed);
            let requests = stats_requests.load(Ordering::Relaxed);
            let qps = if elapsed > 0 { requests / elapsed } else { 0 };

            println!(
                "[{}s] 总连接: {}, 活跃: {}, 总请求: {}, QPS: {}",
                elapsed, total, active, requests, qps
            );
        }
    });

    // 维护所有客户端连接
    let mut clients: HashMap<RawFd, ClientState> = HashMap::new();

    // 事件缓冲区
    let mut events = vec![
        KEvent::new(
            0,
            EventFilter::EVFILT_READ,
            EventFlag::empty(),
            FilterFlag::empty(),
            0,
            0
        );
        args.max_events
    ];

    // 主事件循环
    loop {
        // 等待事件（100ms 超时）
        let timeout = Some(libc::timespec {
            tv_sec: 0,
            tv_nsec: 100_000_000,
        });
        let n = kq
            .kevent(&[], &mut events, timeout)
            .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

        if n == 0 {
            // 超时，继续下一轮
            continue;
        }

        // 处理所有就绪事件
        for i in 0..n {
            let event = &events[i];
            let fd = event.ident() as RawFd;

            if fd == listener_fd {
                // 新连接到达
                handle_accept(
                    &listener,
                    &kq,
                    &mut clients,
                    &total_connections,
                    &active_connections,
                    args.verbose,
                )?;
            } else {
                // 客户端数据就绪
                let should_close = match clients.get_mut(&fd) {
                    Some(client) => {
                        match handle_client_data(client, &total_requests, args.verbose) {
                            Ok(false) => false,
                            Ok(true) => true,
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
                    // 从 kqueue 注销
                    let changelist = [KEvent::new(
                        fd as usize,
                        EventFilter::EVFILT_READ,
                        EventFlag::EV_DELETE,
                        FilterFlag::empty(),
                        0,
                        0,
                    )];
                    let _ = kq.kevent(&changelist, &mut [], None);

                    clients.remove(&fd);
                    active_connections.fetch_sub(1, Ordering::Relaxed);

                    if args.verbose {
                        println!("  [fd {}] 连接关闭", fd);
                    }
                }
            }
        }
    }
}

#[cfg(target_os = "macos")]
fn handle_accept(
    listener: &TcpListener,
    kq: &Kqueue,
    clients: &mut HashMap<RawFd, ClientState>,
    total_connections: &Arc<AtomicU64>,
    active_connections: &Arc<AtomicU64>,
    verbose: bool,
) -> io::Result<()> {
    // 接受所有等待的连接
    loop {
        match listener.accept() {
            Ok((stream, addr)) => {
                let fd = stream.as_raw_fd();
                set_nonblocking(fd, true)?;

                // 注册到 kqueue
                let changelist = [KEvent::new(
                    fd as usize,
                    EventFilter::EVFILT_READ,
                    EventFlag::EV_ADD | EventFlag::EV_ENABLE,
                    FilterFlag::empty(),
                    0,
                    0,
                )];

                kq.kevent(&changelist, &mut [], None)
                    .map_err(|e| io::Error::new(io::ErrorKind::Other, e))?;

                total_connections.fetch_add(1, Ordering::Relaxed);
                active_connections.fetch_add(1, Ordering::Relaxed);

                if verbose {
                    println!("  [fd {}] 新连接: {}", fd, addr);
                }

                clients.insert(fd, ClientState::new(stream));
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => {
                break;
            }
            Err(e) => {
                eprintln!("接受连接错误: {}", e);
                break;
            }
        }
    }
    Ok(())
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
fn handle_client_data(
    client: &mut ClientState,
    requests: &Arc<AtomicU64>,
    _verbose: bool,
) -> io::Result<bool> {
    use std::io::Read;

    let mut buf = [0u8; 8192];

    loop {
        match client.stream.read(&mut buf) {
            Ok(0) => return Ok(true), // EOF
            Ok(n) => {
                // 处理接收到的数据，按行处理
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
                return Ok(false);
            }
            Err(e) => return Err(e),
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("此实现仅支持 macOS/BSD (kqueue)");
    eprintln!("Linux 请使用 epoll 实现");
    std::process::exit(1);
}
