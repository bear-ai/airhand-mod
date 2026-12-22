# Embedded in the updater and run by /bin/sh in a separate session.
# $1 old pid, $2 app, $3 optional stale bundle id, $4 launch flag,
# $5 random handoff tag, $6 log directory, $7 private receipt directory.
umask 077
PATH=/usr/bin:/bin
export PATH
logfile="$6/update.log"
if ! mkdir -p "$6" || [ -L "$logfile" ]; then
    logfile=/dev/null
elif [ -f "$logfile" ] && [ "$(stat -f %z "$logfile")" -gt 524288 ]; then
    mv -f "$logfile" "$logfile.1"
fi
log() { printf '%s helper=%s %s\n' "$(date +%s)" "$$" "$*" >>"$logfile"; }
log "waiting_for_exit pid=$1"
n=0
while kill -0 "$1" 2>/dev/null; do
    n=$((n+1))
    if [ "$n" -ge 300 ]; then log "old_process_timeout"; exit 1; fi
    sleep 0.2
done
if [ -n "$3" ]; then /usr/bin/tccutil reset All "$3" || log "permission_reset_failed"; fi
# Allow LaunchServices to retire the old registration before opening the new bundle.
sleep 1
ready="$7/ready"
if mkdir "$7"; then
    trap 'unlink "$ready" 2>/dev/null; rmdir "$7" 2>/dev/null' EXIT
else
    log "receipt_directory_failed using_process_check"
    ready=
fi
binary="$2/Contents/MacOS/airhand"
confirmed() {
    if [ -n "$ready" ]; then
        [ -f "$ready" ] || return 1
        IFS= read -r pid < "$ready" || return 1
        result=window_confirmed
    else
        pid=$(ps -axo pid=,comm= | awk -v path="$binary" '{p=$1; sub(/^[[:space:]]*[0-9]+[[:space:]]+/, ""); if ($0 == path) {print p; exit}}')
        result=process_confirmed
    fi
    case "$pid" in ''|0|*[!0-9]*) return 1;; esac
    kill -0 "$pid" 2>/dev/null || return 1
    sleep 2
    kill -0 "$pid" 2>/dev/null || return 1
    log "$result pid=$pid attempt=$attempt"
    exit 0
}
attempt=1
while [ "$attempt" -le 4 ]; do
    confirmed
    log "open attempt=$attempt"
    /usr/bin/open "$2" --args "$4" "--airhand-restart=$5" &
    opener=$!
    n=0
    while kill -0 "$opener" 2>/dev/null && [ "$n" -lt 20 ]; do
        confirmed
        sleep 0.25
        n=$((n+1))
    done
    if kill -0 "$opener" 2>/dev/null; then
        log "open_timeout attempt=$attempt"
        # Only stop our own open command, never the remote desktop process.
        kill "$opener" 2>/dev/null
        rc=124
    else
        wait "$opener"
        rc=$?
    fi
    if [ "$rc" -ne 0 ]; then
        log "open_failed attempt=$attempt status=$rc"
    else
        n=0
        while [ "$n" -lt 30 ]; do
            confirmed
            sleep 0.5
            n=$((n+1))
        done
        confirmed
        log "window_timeout attempt=$attempt"
    fi
    if [ "$attempt" -eq 4 ]; then break; fi
    sleep $((1 << (attempt-1)))
    attempt=$((attempt+1))
done
confirmed
log "restart_failed attempts=4"
exit 1
