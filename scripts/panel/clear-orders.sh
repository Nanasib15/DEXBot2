#!/bin/bash
# clear-orders.sh (panel variant) - Clear persisted order files, NON-INTERACTIVE.
#
# Mirrors scripts/clear-orders.sh but WITHOUT the internal `read -p` y/n prompt.
# It is meant to be launched by the DEXBot2 dashboard (dexbot2-webd / TUI),
# where the destructive action is already gated behind the typed DELETE token
# enforced in dexbot2-core. Do not wire this into interactive human workflows;
# use the prompt-carrying scripts/clear-orders.sh for that.
#
# Deletes all files under profiles/orders. Bots regenerate grids on next run.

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

log_info()    { echo -e "${BLUE}[INFO]${NC} $1"; }
log_success() { echo -e "${GREEN}[SUCCESS]${NC} $1"; }
log_warning() { echo -e "${YELLOW}[WARNING]${NC} $1"; }
log_error()   { echo -e "${RED}[ERROR]${NC} $1"; }

log_info "=========================================="
log_info "DEXBot2 Clear Orders (panel / non-interactive)"
log_info "=========================================="
log_info "Orders Directory: $ORDERS_DIR"

if [ ! -d "$ORDERS_DIR" ]; then
    log_warning "Orders directory does not exist: $ORDERS_DIR"
    log_info "Nothing to clean"
    exit 0
fi

FILE_COUNT=$(find "$ORDERS_DIR" -type f 2>/dev/null | wc -l)

if [ "$FILE_COUNT" -eq 0 ]; then
    log_info "No order files found in $ORDERS_DIR"
    exit 0
fi

log_info "Deleting $FILE_COUNT file(s):"
find "$ORDERS_DIR" -type f 2>/dev/null | while read -r file; do
    SIZE=$(du -h "$file" | cut -f1)
    echo -e "${BLUE}  -${NC} $(basename "$file") ($SIZE)"
done

# Confirmation already provided via the dashboard DELETE token — delete now.
find "$ORDERS_DIR" -type f 2>/dev/null -delete

REMAINING=$(find "$ORDERS_DIR" -type f 2>/dev/null | wc -l)

log_info "=========================================="
if [ "$REMAINING" -eq 0 ]; then
    log_success "All order files cleared! Total deleted: $FILE_COUNT"
    log_info "Bots will regenerate their grids on next run."
else
    log_warning "Cleanup incomplete. Remaining files: $REMAINING"
    exit 1
fi
log_info "=========================================="

exit 0
