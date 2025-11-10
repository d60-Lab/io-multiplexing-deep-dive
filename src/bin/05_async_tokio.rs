/// Tokio 异步运行时模型
///
/// ## 原理
/// 基于 Rust async/await 的现代异步编程模型：
/// - 用户态协程（绿色线程）
/// - 编译器生成状态机
/// - 基于 epoll/kqueue 的事件循环
/// - M:N 调度模型（多个任务映射到少量线程）
///
/// ## Tokio 运行时
/// - Work-stealing 线程池
/// - 异步 IO 抽象层
/// - 零成本抽象（编译时优化）
/// - 内置负载均衡
///
/// ## 优点
/// - 极低的内存开销（协程比线程轻量）
/// - 自动并发（runtime 调度）
/// - 优雅的异步代码（async/await 语法）
/// - 充分利用多核 CPU
///
/// ## 相比手写事件循环的优势
/// - 不需要手动管理状态机
/// - 编译器保证内存安全
/// - 生态丰富（tokio 生态）
///
/// ## 性能特点
/// - 支持百万级并发连接
/// - 近乎线性的多核扩展
/// - CPU 密集型任务可以 spawn_blocking
///
/// ## 适用场景
/// - 高并发网络服务
/// - 微服务架构
/// - 生产环境首选
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use io_multiplexing::common::DEFAULT_PORT;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time;

#[derive(Parser, Debug)]
#[command(name = "05_async_tokio")]
#[command(about = "Tokio 异步运行时模型 - 现代异步编程")]
struct Args {
    /// 监听端口
    #[arg(short, long, default_value_t = DEFAULT_PORT)]
    port: u16,

    /// 是否显示详细日志
    #[arg(short, long)]
    verbose: bool,

    /// 工作线程数（默认为 CPU 核心数）
    #[arg(long)]
    worker_threads: Option<usize>,
}

#[tokio::main]
async fn main() -> std::io::Result<()> {
    let args = Args::parse();

    // 根据参数配置 runtime（如果指定了工作线程数）
    if let Some(_threads) = args.worker_threads {
        // 已经通过 #[tokio::main] 启动了 runtime
        // 如果需要自定义，应该手动构建 runtime
    }

    println!("==============================================");
    println!("  Tokio 异步运行时模型");
    println!("  模式: async/await + epoll/kqueue");
    println!("==============================================");
    println!();
    println!("监听端口: {}", args.port);
    println!("工作线程: {} (CPU 核心数)", num_cpus::get());
    println!("特点: 协程调度，百万级并发");
    println!();

    let addr = format!("127.0.0.1:{}", args.port);
    let listener = TcpListener::bind(&addr).await?;

    println!("✓ 服务器启动成功: {}", addr);
    println!("✓ Tokio 运行时就绪");
    println!("等待客户端连接...\n");

    // 统计信息
    let total_connections = Arc::new(AtomicU64::new(0));
    let active_connections = Arc::new(AtomicU64::new(0));
    let total_requests = Arc::new(AtomicU64::new(0));

    // 定期打印统计信息
    let stats_connections = Arc::clone(&total_connections);
    let stats_active = Arc::clone(&active_connections);
    let stats_requests = Arc::clone(&total_requests);

    tokio::spawn(async move {
        let start = std::time::Instant::now();
        let mut interval = time::interval(Duration::from_secs(5));
        loop {
            interval.tick().await;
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
    loop {
        match listener.accept().await {
            Ok((stream, addr)) => {
                let conn_num = total_connections.fetch_add(1, Ordering::Relaxed) + 1;
                let active = Arc::clone(&active_connections);
                let requests = Arc::clone(&total_requests);
                let verbose = args.verbose;

                // 为每个连接 spawn 一个异步任务（协程）
                tokio::spawn(async move {
                    active.fetch_add(1, Ordering::Relaxed);

                    if verbose {
                        println!("  [连接 {}] 新连接: {}", conn_num, addr);
                    }

                    if let Err(e) = handle_client(stream, conn_num, &requests, verbose).await {
                        if verbose {
                            eprintln!("  [连接 {}] 错误: {}", conn_num, e);
                        }
                    }

                    active.fetch_sub(1, Ordering::Relaxed);

                    if verbose {
                        println!("  [连接 {}] 连接关闭", conn_num);
                    }
                });
            }
            Err(e) => {
                eprintln!("连接错误: {}", e);
            }
        }
    }
}

/// 处理单个客户端连接（异步版本）
async fn handle_client(
    stream: TcpStream,
    conn_num: u64,
    requests: &Arc<AtomicU64>,
    verbose: bool,
) -> std::io::Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line = String::new();
    let mut count = 0;

    loop {
        line.clear();

        // 异步读取一行
        let n = reader.read_line(&mut line).await?;

        if n == 0 {
            // EOF - 客户端关闭连接
            break;
        }

        // 异步写回
        writer.write_all(line.as_bytes()).await?;
        writer.flush().await?;

        count += 1;
        requests.fetch_add(1, Ordering::Relaxed);
    }

    if verbose {
        println!("  [连接 {}] 处理了 {} 个请求", conn_num, count);
    }

    Ok(())
}
