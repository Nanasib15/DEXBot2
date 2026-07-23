#!/bin/bash
# clear-logs.sh (panel variant) - Clear log files, NON-INTERACTIVE.
#
# Mirrors scripts/clear-logs.sh but WITHOUT the internal `read -p` y/n prompt.
# Launched by the DEXBot2 dashboard, where deletion is already gated behind the
# typed DELETE token enforced in dexbot2-core. Use scripts/clear-logs.sh for
# interactive human workflows.
#
# Deletes all *.log files under profiles/logs.

set -e

RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m'

# This script lives in scripts/panel/, so the project root is two levels up.
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(dirname "$(dirname "$SCRIPT_DIR")")"
LOGS_DIR="${PROJECT_ROOT}/profiles/logs"

log_info()    { echo -e "${BLUE}[INFO]${NC} $1"; }
log_success() { echo -e "${GREEN}[SUCCESS]${NC} $1"; }
log_warning() { echo -e "${YELLOW}[WARNING]${NC} $1"; }
log_error()   { echo -e "${RED}[ERROR]${NC} $1"; }

log_info "=========================================="
log_info "DEXBot2 Clear Logs (panel / non-interactive)"
log_info "=========================================="
log_info "Logs Directory: $LOGS_DIR"

if [ ! -d "$LOGS_DIR" ]; then
    log_warning "Logs directory does not exist: $LOGS_DIR"
    log_info "Nothing to clean"
    exit 0
fi

LOG_COUNT=$(find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null | wc -l)

if [ "$LOG_COUNT" -eq 0 ]; then
    log_info "No log files found in $LOGS_DIR"
    exit 0
fi

log_info "Deleting $LOG_COUNT log file(s):"
find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null | while read -r file; do
    SIZE=$(du -h "$file" | cut -f1)
    echo -e "${BLUE}  -${NC} $(basename "$file") ($SIZE)"
done

# Confirmation already provided via the dashboard DELETE token — delete now.
find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null -delete

REMAINING=$(find "$LOGS_DIR" -type f -name "*.log" 2>/dev/null | wc -l)

log_info "=========================================="
if [ "$REMAINING" -eq 0 ]; then
    log_success "All log files cleared! Total deleted: $LOG_COUNT"
else
    log_warning "Cleanup incomplete. Remaining log files: $REMAINING"
    exit 1
fi
log_info "=========================================="

exit 0
