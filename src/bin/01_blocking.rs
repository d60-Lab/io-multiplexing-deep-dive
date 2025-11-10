/// 阻塞 IO 模型 (Blocking I/O)
///
/// ## 原理
/// 最简单的 IO 模型：
/// - 每个客户端连接创建一个独立线程
/// - 线程中使用阻塞 I/O 调用 (read/write)
/// - 当没有数据时，线程被阻塞挂起
///
/// ## 优点
/// - 实现简单直观
/// - 每个连接独立处理，互不影响
/// - 编程模型简单（同步代码）
///
/// ## 缺点
/// - 线程开销大（内存、上下文切换）
/// - 可扩展性差（受限于系统最大线程数）
/// - C10K 问题：无法支持万级并发连接
///
/// ## 性能瓶颈
/// - 每个线程约占用 2-8MB 栈空间
/// - 1000 个连接 ≈ 2-8GB 内存
/// - 线程上下文切换开销显著
use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use clap::Parser;
use io_multiplexing::common::{handle_echo_connection, DEFAULT_PORT};

#[derive(Parser, Debug)]
#[command(name = "01_blocking")]
#[command(about = "阻塞 IO 模型 - 每连接一个线程")]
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
    println!("  阻塞 IO 模型 (Blocking I/O)");
    println!("  模式: 每连接一个线程");
    println!("==============================================");
    println!();
    println!("监听端口: {}", args.port);
    println!("每个客户端连接将创建一个独立线程");
    println!();

    let addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&addr)?;
    println!("✓ 服务器启动成功: {}", addr);
    println!("等待客户端连接...\n");

    // 统计信息
    let total_connections = Arc::new(AtomicU64::new(0));
    let active_connections = Arc::new(AtomicU64::new(0));
    let total_requests = Arc::new(AtomicU64::new(0));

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

    // 主循环：接受连接
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let conn_num = total_connections.fetch_add(1, Ordering::Relaxed) + 1;
                let active = Arc::clone(&active_connections);
                let requests = Arc::clone(&total_requests);
                let verbose = args.verbose;

                // 为每个连接创建新线程
                thread::spawn(move || {
                    active.fetch_add(1, Ordering::Relaxed);

                    if verbose {
                        println!("  [线程 {}] 新连接: {:?}", conn_num, stream.peer_addr());
                    }

                    if let Err(e) = handle_client(stream, conn_num, &requests, verbose) {
                        eprintln!("  [线程 {}] 错误: {}", conn_num, e);
                    }

                    active.fetch_sub(1, Ordering::Relaxed);

                    if verbose {
                        println!("  [线程 {}] 连接关闭", conn_num);
                    }
                });
            }
            Err(e) => {
                eprintln!("连接错误: {}", e);
            }
        }
    }

    Ok(())
}

/// 处理单个客户端连接
fn handle_client(
    stream: TcpStream,
    conn_num: u64,
    requests: &Arc<AtomicU64>,
    verbose: bool,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = stream;

    // 使用共享的 echo 处理逻辑
    let count = handle_echo_connection(&mut reader, &mut writer)?;

    requests.fetch_add(count as u64, Ordering::Relaxed);

    if verbose {
        println!("  [线程 {}] 处理了 {} 个请求", conn_num, count);
    }

    Ok(())
}
