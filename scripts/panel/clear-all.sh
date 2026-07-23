#!/bin/bash
# clear-all.sh (panel variant) - Clear order, log, and market adapter files,
# NON-INTERACTIVE.
#
# Mirrors scripts/clear-all.sh but WITHOUT the internal `read -p` y/n prompt.
# Launched by the DEXBot2 dashboard, where deletion is already gated behind the
# typed DELETE token enforced in dexbot2-core. Use scripts/clear-all.sh for
# interactive human workflows.
#
# Deletes profiles/orders/*, profiles/logs/*.log, and market_adapter data/state.

set -e

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m'

# This script lives in scripts/panel/, so the project root is two levels up.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$(dirname "$SCRIPT_DIR")")"
ORDERS_DIR="${PROJECT_ROOT}/profiles/orders"
LOGS_DIR="${PROJECT_ROOT}/profiles/logs"
MA_DATA_DIR="${PROJECT_ROOT}/market_adapter/data"
MA_STATE_DIR="${PROJECT_ROOT}/market_adapter/state"

log_info()    { echo -e "${BLUE}[INFO]${NC} $1"; }
log_success() { echo -e "${GREEN}[SUCCESS]${NC} $1"; }
log_warning() { echo -e "${YELLOW}[WARNING]${NC} $1"; }
log_error()   { echo -e "${RED}[ERROR]${NC} $1"; }

log_info "=========================================="
log_info "DEXBot2 Clear All (panel / non-interactive)"
log_info "=========================================="
log_info "Orders directory:               $ORDERS_DIR"
log_info "Logs directory:                 $LOGS_DIR"
log_info "Market adapter data directory:  $MA_DATA_DIR"
log_info "Market adapter state directory: $MA_STATE_DIR"

ORDER_COUNT=0
LOG_COUNT=0
MA_DATA_COUNT=0
MA_STATE_COUNT=0

[ -d "$ORDERS_DIR" ]   && ORDER_COUNT=$(find "$ORDERS_DIR" -type f 2>/dev/null | wc -l)
[ -d "$LOGS_DIR" ]     && LOG_COUNT=$(find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null | wc -l)
[ -d "$MA_DATA_DIR" ]  && MA_DATA_COUNT=$(find "$MA_DATA_DIR" -type f 2>/dev/null | wc -l)
[ -d "$MA_STATE_DIR" ] && MA_STATE_COUNT=$(find "$MA_STATE_DIR" -type f 2>/dev/null | wc -l)

TOTAL_COUNT=$((ORDER_COUNT + LOG_COUNT + MA_DATA_COUNT + MA_STATE_COUNT))

if [ "$TOTAL_COUNT" -eq 0 ]; then
    log_info "No matching files found to delete."
    exit 0
fi

log_info "Deleting $ORDER_COUNT order, $LOG_COUNT log, $MA_DATA_COUNT data, $MA_STATE_COUNT state file(s)"

# Confirmation already provided via the dashboard DELETE token — delete now.
[ "$ORDER_COUNT" -gt 0 ]    && find "$ORDERS_DIR" -type f 2>/dev/null -delete
[ "$LOG_COUNT" -gt 0 ]      && find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null -delete
if [ "$MA_DATA_COUNT" -gt 0 ]; then
    find "$MA_DATA_DIR" -type f 2>/dev/null -delete
    find "$MA_DATA_DIR" -type d -empty 2>/dev/null -delete
fi
[ "$MA_STATE_COUNT" -gt 0 ] && find "$MA_STATE_DIR" -type f 2>/dev/null -delete

REMAINING_ORDERS=0
REMAINING_LOGS=0
REMAINING_MA_DATA=0
REMAINING_MA_STATE=0

[ -d "$ORDERS_DIR" ]   && REMAINING_ORDERS=$(find "$ORDERS_DIR" -type f 2>/dev/null | wc -l)
[ -d "$LOGS_DIR" ]     && REMAINING_LOGS=$(find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null | wc -l)
[ -d "$MA_DATA_DIR" ]  && REMAINING_MA_DATA=$(find "$MA_DATA_DIR" -type f 2>/dev/null | wc -l)
[ -d "$MA_STATE_DIR" ] && REMAINING_MA_STATE=$(find "$MA_STATE_DIR" -type f 2>/dev/null | wc -l)

log_info "=========================================="
if [ "$REMAINING_ORDERS" -eq 0 ] && [ "$REMAINING_LOGS" -eq 0 ] && [ "$REMAINING_MA_DATA" -eq 0 ] && [ "$REMAINING_MA_STATE" -eq 0 ]; then
    log_success "All files cleared! Total deleted: $TOTAL_COUNT (orders: $ORDER_COUNT, logs: $LOG_COUNT, ma_data: $MA_DATA_COUNT, ma_state: $MA_STATE_COUNT)"
    log_info "Bots regenerate grids; market adapter re-bootstraps on next run."
else
    log_warning "Cleanup incomplete — remaining: orders=$REMAINING_ORDERS logs=$REMAINING_LOGS ma_data=$REMAINING_MA_DATA ma_state=$REMAINING_MA_STATE"
    exit 1
fi
log_info "=========================================="

exit 0
