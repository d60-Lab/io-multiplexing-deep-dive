#!/bin/bash
# IO 多路复用性能对比测试脚本
# 兼容 bash 3.2+

set -e

# 获取脚本所在目录和项目根目录
SCRIPT_DIR="$( cd "$( dirname "${BASH_SOURCE[0]}" )" && pwd )"
PROJECT_ROOT="$( cd "$SCRIPT_DIR/.." && pwd )"

# 颜色输出
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

# 配置
TEST_DURATION=30
RESULT_DIR="${PROJECT_ROOT}/results"
TIMESTAMP=$(date +%Y%m%d_%H%M%S)

# 测试配置：并发连接数数组
CONNECTIONS=(10 50 100 500 1000)

# 服务器列表（使用两个平行数组代替关联数组）
SERVER_NAMES=(01_blocking 02_select 03_poll 04_epoll_kqueue 05_async_tokio)
SERVER_PORTS=(8081 8082 8083 8084 8085)

echo "=============================================="
echo "  IO 多路复用性能对比测试"
echo "=============================================="
echo ""

# 检查并提高文件描述符限制
CURRENT_LIMIT=$(ulimit -n)
REQUIRED_LIMIT=10240

if [ "$CURRENT_LIMIT" -lt "$REQUIRED_LIMIT" ]; then
    echo -e "${YELLOW}⚠ 当前 fd 限制: $CURRENT_LIMIT (需要至少 $REQUIRED_LIMIT)${NC}"
    echo "正在提高 fd 限制..."
    ulimit -n $REQUIRED_LIMIT 2>/dev/null || true
    NEW_LIMIT=$(ulimit -n)
    echo -e "${GREEN}✓ fd 限制已提高到: $NEW_LIMIT${NC}"
else
    echo -e "${GREEN}✓ fd 限制: $CURRENT_LIMIT (满足要求)${NC}"
fi
echo ""

echo "测试时长: ${TEST_DURATION}s"
echo "并发级别: ${CONNECTIONS[@]}"
echo "结果目录: ${RESULT_DIR}"
echo ""

# 创建结果目录
mkdir -p "$RESULT_DIR"

# 编译项目
echo -e "${YELLOW}编译项目...${NC}"
cd "$PROJECT_ROOT"
cargo build --release 2>&1 | tail -5
echo -e "${GREEN}✓ 编译完成${NC}"
echo ""

# 等待端口可用
wait_for_port() {
    local port=$1
    local timeout=10
    local elapsed=0

    while ! nc -z 127.0.0.1 $port 2>/dev/null; do
        sleep 0.5
        elapsed=$((elapsed + 1))
        if [ $elapsed -ge $((timeout * 2)) ]; then
            echo -e "${RED}✗ 端口 $port 启动超时${NC}"
            return 1
        fi
    done
    return 0
}

# 停止服务器
stop_server() {
    local pid=$1
    if [ -n "$pid" ] && kill -0 $pid 2>/dev/null; then
        echo "  停止服务器 (PID: $pid)"
        kill $pid 2>/dev/null || true
        sleep 2
        kill -9 $pid 2>/dev/null || true
    fi
}

# 测试单个服务器
test_server() {
    local server_name=$1
    local port=$2

    echo -e "${YELLOW}测试: $server_name${NC}"
    echo "----------------------------------------"

    # 启动服务器
    echo "  启动服务器 (端口: $port)..."
    "$PROJECT_ROOT/target/release/$server_name" --port $port > "$RESULT_DIR/${server_name}_server.log" 2>&1 &
    local server_pid=$!

    # 等待服务器启动
    if ! wait_for_port $port; then
        stop_server $server_pid
        echo -e "${RED}  ✗ 服务器启动失败${NC}"
        echo ""
        return 1
    fi

    echo -e "${GREEN}  ✓ 服务器启动成功 (PID: $server_pid)${NC}"
    sleep 1

    # 对每个并发级别进行测试
    for conns in "${CONNECTIONS[@]}"; do
        echo "  测试 $conns 并发连接..."

        local output_file="$RESULT_DIR/${server_name}_c${conns}.json"

        # 根据不同模型调整并发数
        local actual_conns=$conns
        if [ "$server_name" = "01_blocking" ] && [ $conns -gt 500 ]; then
            echo -e "${YELLOW}    ⚠ Blocking 模型跳过 $conns 连接（线程限制）${NC}"
            continue
        fi

        "$PROJECT_ROOT/target/release/client" \
            --host 127.0.0.1 \
            --port $port \
            --connections $actual_conns \
            --duration $TEST_DURATION \
            --latency \
            --output "$output_file" \
            --server-type "$server_name" \
            > "$RESULT_DIR/${server_name}_c${conns}_client.log" 2>&1

        if [ $? -eq 0 ]; then
            # 提取关键指标
            if command -v jq &> /dev/null; then
                local qps=$(jq -r '.qps' "$output_file" 2>/dev/null | awk '{printf "%.0f", $1}')
                local p99=$(jq -r '.latency_p99' "$output_file" 2>/dev/null | awk '{printf "%.2f", $1}')
                echo -e "${GREEN}    ✓ QPS: $qps, P99延迟: ${p99}ms${NC}"
            else
                echo -e "${GREEN}    ✓ 测试完成（安装 jq 查看详细结果）${NC}"
            fi
        else
            echo -e "${RED}    ✗ 测试失败${NC}"
        fi

        sleep 2
    done

    # 停止服务器
    stop_server $server_pid

    echo -e "${GREEN}  ✓ 测试完成${NC}"
    echo ""
}

# 主测试流程
main() {
    # 检查依赖
    if ! command -v jq &> /dev/null; then
        echo -e "${YELLOW}警告: 未安装 jq，无法解析 JSON 结果${NC}"
        echo "  macOS: brew install jq"
        echo "  Linux: apt-get install jq 或 yum install jq"
        echo ""
    fi

    if ! command -v nc &> /dev/null; then
        echo -e "${RED}错误: 未安装 nc (netcat)${NC}"
        exit 1
    fi

    # 测试所有服务器
    for i in "${!SERVER_NAMES[@]}"; do
        server_name="${SERVER_NAMES[$i]}"
        port="${SERVER_PORTS[$i]}"
        test_server "$server_name" "$port"
    done

    # 生成汇总报告
    echo -e "${YELLOW}生成汇总报告...${NC}"
    generate_summary

    echo -e "${GREEN}=============================================="
    echo "  所有测试完成！"
    echo "=============================================="
    echo -e "${NC}"
    echo "结果保存在: $RESULT_DIR"
    echo "查看汇总: cat $RESULT_DIR/summary_${TIMESTAMP}.txt"
}

# 生成汇总报告
generate_summary() {
    local summary_file="$RESULT_DIR/summary_${TIMESTAMP}.txt"

    {
        echo "=============================================="
        echo "  IO 多路复用性能对比汇总"
        echo "=============================================="
        echo ""
        echo "测试时间: $(date)"
        echo "测试时长: ${TEST_DURATION}s"
        echo ""
        echo "----------------------------------------"
        echo "QPS 对比 (req/s)"
        echo "----------------------------------------"
        printf "%-20s" "模型"
        for conns in "${CONNECTIONS[@]}"; do
            printf "%12s" "${conns}c"
        done
        echo ""
        echo "----------------------------------------"

        for server_name in "${SERVER_NAMES[@]}"; do
            if [ ! -f "$RESULT_DIR/${server_name}_c10.json" ]; then
                continue
            fi

            printf "%-20s" "$server_name"
            for conns in "${CONNECTIONS[@]}"; do
                local file="$RESULT_DIR/${server_name}_c${conns}.json"
                if [ -f "$file" ] && command -v jq &> /dev/null; then
                    local qps=$(jq -r '.qps' "$file" 2>/dev/null | awk '{printf "%.0f", $1}')
                    printf "%12s" "$qps"
                else
                    printf "%12s" "N/A"
                fi
            done
            echo ""
        done

        echo ""
        echo "----------------------------------------"
        echo "P99 延迟 (ms)"
        echo "----------------------------------------"
        printf "%-20s" "模型"
        for conns in "${CONNECTIONS[@]}"; do
            printf "%12s" "${conns}c"
        done
        echo ""
        echo "----------------------------------------"

        for server_name in "${SERVER_NAMES[@]}"; do
            if [ ! -f "$RESULT_DIR/${server_name}_c10.json" ]; then
                continue
            fi

            printf "%-20s" "$server_name"
            for conns in "${CONNECTIONS[@]}"; do
                local file="$RESULT_DIR/${server_name}_c${conns}.json"
                if [ -f "$file" ] && command -v jq &> /dev/null; then
                    local p99=$(jq -r '.latency_p99' "$file" 2>/dev/null | awk '{printf "%.2f", $1}')
                    printf "%12s" "$p99"
                else
                    printf "%12s" "N/A"
                fi
            done
            echo ""
        done

    } | tee "$summary_file"
}

# 捕获 Ctrl+C
trap 'echo -e "\n${YELLOW}测试中断${NC}"; exit 1' INT

# 运行主函数
main
