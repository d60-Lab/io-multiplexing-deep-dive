#!/bin/bash

# Rust IO性能测试脚本 - Mac版（改进版）
# - 兼容 macOS 无 timeout 情况（支持 gtimeout，或回退到看门狗方式）
# - 采集客户端输出，解析“总请求数/平均QPS”
# - 采样服务器峰值RSS内存
# - 生成结果汇总表（含实现复杂度与生产建议）
# - 可从仓库根目录调用（自动切换到脚本所在目录）
# - 结束时自动更新 blog.md 顶部核心性能表格（若存在更新脚本）

set -euo pipefail

# 进入脚本所在目录，确保 cargo 与 target 路径正确（允许在项目根执行脚本）
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "$SCRIPT_DIR"

RESULT_FILE="result.txt"
SUMMARY_CSV="summary.csv"

# 选择可用的 timeout 命令
TIMEOUT_CMD=""
if command -v timeout >/dev/null 2>&1; then
  TIMEOUT_CMD="timeout"
elif command -v gtimeout >/dev/null 2>&1; then
  TIMEOUT_CMD="gtimeout"
fi

# 以超时方式运行命令（若无 timeout 则使用看门狗）
run_with_timeout() {
  local seconds="$1"
  shift
  if [ -n "$TIMEOUT_CMD" ]; then
    "$TIMEOUT_CMD" "$seconds" "$@"
    return $?
  fi
  # 无 timeout/gtimeout 时的回退方案
  "$@" &
  local pid=$!
  (
    sleep "$seconds"
    if kill -0 "$pid" 2>/dev/null; then
      kill -TERM "$pid" 2>/dev/null || true
    fi
  ) &
  local watchdog=$!
  wait "$pid" 2>/dev/null || true
  kill "$watchdog" 2>/dev/null || true
  return 0
}

# 峰值RSS采样（KB），以0.5s为间隔
start_rss_sampler() {
  local pid="$1"
  local out_var_name="$2"
  local max_rss_kb=0
  while kill -0 "$pid" 2>/dev/null; do
    local rss
    rss=$(ps -o rss= -p "$pid" 2>/dev/null | awk '{print $1}' || echo "")
    if [ -n "$rss" ]; then
      if [ "$rss" -gt "$max_rss_kb" ]; then
        max_rss_kb="$rss"
      fi
    fi
    sleep 0.5
  done
  eval "$out_var_name=$max_rss_kb"
}

# 等待端口可用（服务器真正开始监听）
wait_for_port() {
  local host_port="$1"
  local timeout_sec="${2:-20}"
  local start_ts
  start_ts=$(date +%s)
  while true; do
    # 使用 lsof 或 nc 检测
    if (command -v lsof >/dev/null 2>&1 && lsof -iTCP@"${host_port}" -sTCP:LISTEN >/dev/null 2>&1) || \
       (command -v nc >/dev/null 2>&1 && nc -z $(echo "${host_port}" | sed 's/:/ /') >/dev/null 2>&1); then
      return 0
    fi
    if [ $(( $(date +%s) - start_ts )) -ge "$timeout_sec" ]; then
      echo "端口 ${host_port} 在 ${timeout_sec}s 内未就绪" >&2
      return 1
    fi
    sleep 0.3
  done
}

# 根据二进制名称给出实现复杂度与建议（静态映射，用于汇总表）
complexity_for() {
  case "$1" in
    blocking) echo "⭐ 简单" ;;
    select_poll) echo "⭐⭐ 中等" ;;
    kqueue) echo "⭐⭐⭐⭐ 极复杂" ;;
    tokio_server) echo "⭐⭐ 中等" ;;
    *) echo "未知" ;;
  esac
}
advice_for() {
  case "$1" in
    blocking) echo "✅ 推荐" ;;
    select_poll) echo "⚠️ 仅学习用" ;;
    kqueue) echo "❌ 避免" ;;
    tokio_server) echo "✅ 高并发推荐" ;;
    *) echo "未知" ;;
  esac
}
model_name_for() {
  case "$1" in
    blocking) echo "阻塞IO" ;;
    select_poll) echo "select/poll" ;;
    kqueue) echo "kqueue" ;;
    tokio_server) echo "tokio" ;;
    *) echo "$1" ;;
  esac
}

# 初始化结果文件
echo "=== Rust IO性能测试 (Mac环境) ===" > "$RESULT_FILE"
echo "测试时间: $(date)" >> "$RESULT_FILE"
echo "测试环境: $(uname -a)" >> "$RESULT_FILE"
echo "" >> "$RESULT_FILE"
echo "name,binary,avg_qps,total_requests,peak_rss_kb" > "$SUMMARY_CSV"

# 测试函数
run_test() {
  local name="$1"
  local port="$2"
  local binary="$3"
  local connections="$4"

  echo "测试 $name ..."
  {
    echo "=== $name ==="
    echo "并发连接: $connections"
  } >> "$RESULT_FILE"

  # 启动服务器
  local server_log="server_${port}_${binary}.log"
  : > "$server_log"

  # 为 realistic_kqueue 传递模拟参数：1s 延迟 + verbose
  local server_extra_args=""
  if [ "$binary" = "realistic_kqueue" ]; then
    server_extra_args="--delay-ms 1000 --verbose"
  fi

  ./target/release/"$binary" --addr 127.0.0.1:"$port" $server_extra_args > "$server_log" 2>&1 &
  local server_pid=$!

  # 等待服务器启动（避免客户端因端口未就绪而提前退出）
  if ! wait_for_port "127.0.0.1:$port" 20; then
    # 兼容无 lsof/nc 或特殊环境，保守等待
    sleep 2
  fi

  # 启动RSS采样（后台 subshell 中运行，保存 PID 以避免竞争）
  local sampler_tmp="$(mktemp)"
  (
    max_rss_kb=0
    start_rss_sampler "$server_pid" max_rss_kb
    echo "$max_rss_kb" > "$sampler_tmp"
  ) &
  local rss_sampler_pid=$!

  # 客户端日志
  local client_log="client_${port}.log"
  : > "$client_log"

  # 运行客户端（持续 args.duration 秒）；超时保护=duration+15
  run_with_timeout $((duration + 15)) ./target/release/client \
    --addr 127.0.0.1:"$port" \
    --connections "$connections" \
    --duration "$duration" >> "$client_log" 2>&1

  # 将客户端输出追加进结果文件
  cat "$client_log" >> "$RESULT_FILE"

  # 停止服务器
  kill "$server_pid" 2>/dev/null || true
  wait "$server_pid" 2>/dev/null || true

  # 等待采样进程结束，避免竞争导致峰值为 0
  wait "$rss_sampler_pid" 2>/dev/null || true

  # 读取峰值RSS
  local peak_rss_kb="0"
  if [ -s "$sampler_tmp" ]; then
    peak_rss_kb="$(cat "$sampler_tmp" | tr -d '\n' || echo 0)"
  fi
  rm -f "$sampler_tmp"

  # 解析客户端统计
  local total_requests avg_qps
  total_requests="$(grep -E "总请求数:" "$client_log" | tail -1 | awk -F': ' '{print $2}' | tr -d '\r' || true)"
  avg_qps="$(grep -E "平均QPS:" "$client_log" | tail -1 | awk -F': ' '{print $2}' | tr -d '\r' || true)"
  if [ -z "$total_requests" ]; then total_requests="0"; fi
  if [ -z "$avg_qps" ]; then avg_qps="0"; fi

  # 追加解析结果到结果文件
  {
    echo "峰值RSS(KB): $peak_rss_kb"
    echo ""
  } >> "$RESULT_FILE"

  # 记录到汇总CSV
  echo "$name,$binary,$avg_qps,$total_requests,$peak_rss_kb" >> "$SUMMARY_CSV"

  echo "$name 测试完成"
}

# 测试参数
duration=10

# 仅编译基准测试所需的二进制，避免无关/有错误的目标影响构建
echo "编译所需二进制: blocking select_poll kqueue tokio_server realistic_blocking realistic_kqueue client"
cargo build --release \
  --bin blocking \
  --bin select_poll \
  --bin kqueue \
  --bin tokio_server \
  --bin realistic_blocking \
  --bin realistic_kqueue \
  --bin client \
  --quiet

echo "开始测试..."

# 1. 阻塞IO测试 (1000并发)
run_test "阻塞IO (Blocking)" 8080 blocking 1000

# 2. select/poll测试 (1000并发)
run_test "select/poll" 8081 select_poll 1000

# 3. kqueue测试 (1000并发)
run_test "kqueue (Mac版epoll)" 8082 kqueue 1000

# 4. Tokio测试 (1000并发)
run_test "Tokio异步" 8083 tokio_server 1000

# 5. 真实业务延迟场景：阻塞IO（每请求1秒模拟）
run_test "真实延迟 阻塞IO (1s处理)" 8086 realistic_blocking 1000

# 6. 真实业务延迟场景：kqueue（事件循环中阻塞演示）
run_test "真实延迟 kqueue (事件循环阻塞)" 8087 realistic_kqueue 1000

# 生成汇总表
{
  echo ""
  echo "=== 结果摘要（表格） ==="
  echo "| IO模型 | 平均QPS | 内存使用(MB) | 实现复杂度 | 生产建议 |"
  echo "|--------|---------|--------------|------------|----------|"
} >> "$RESULT_FILE"

# 从 CSV 汇总生成表格行
tail -n +2 "$SUMMARY_CSV" | while IFS=',' read -r name binary avg_qps total_requests peak_rss_kb; do
  # 内存MB
  mem_mb=$(awk "BEGIN {printf \"%.1f\", ($peak_rss_kb)/1024}")
  # 规范化模型名
  model_cn=$(model_name_for "$binary")
  complexity=$(complexity_for "$binary")
  advice=$(advice_for "$binary")
  printf "| %s | %s | %s | %s | %s |\n" "$model_cn" "$avg_qps" "$mem_mb" "$complexity" "$advice" >> "$RESULT_FILE"
done

echo "所有测试完成!"
echo "结果保存在 $RESULT_FILE"
echo ""
echo "=== 结果摘要 ==="
grep -E "(===|平均QPS:|总请求数:)" "$RESULT_FILE" || true

# 如果存在 0 QPS 的行，输出对应服务器日志尾部帮助诊断
if grep -q ",0," "$SUMMARY_CSV"; then
  echo ""
  echo "=== 异常诊断: 以下为 QPS=0 的服务器日志尾部（最多 50 行） ==="
  while IFS=',' read -r name binary avg_qps total_requests peak_rss_kb; do
    if [ "$avg_qps" = "0" ]; then
      log_file=$(ls server_*_"$binary".log 2>/dev/null | head -1 || echo "")
      if [ -n "$log_file" ]; then
        echo "--- $name ($binary) | 日志: $log_file ---"
        tail -n 50 "$log_file"
      fi
    fi
  done < <(tail -n +2 "$SUMMARY_CSV")
fi

# 自动更新 blog.md 顶部核心性能表格（若更新脚本存在）
if [ -f "./scripts/update_core_table.py" ]; then
  echo "更新 blog.md 核心性能表格..."
  python3 ./scripts/update_core_table.py --blog ../blog.md --csv summary.csv || echo "核心表格更新失败（忽略）"
fi
