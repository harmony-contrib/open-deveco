# Executed on the selected device. The only substitution is a random hex ID.
d=/data/local/tmp/ode-record-@SESSION@
csv=/data/local/tmp/record.csv
umask 077
if [ -e "$csv" ] || [ -L "$csv" ]; then
    echo ODE_PREEXISTING
    exit 0
fi
if ! mkdir "$d"; then
    echo ODE_UNAVAILABLE
    exit 0
fi
owned=no
pid=
identity() {
    [ ! -L "$csv" ] && [ -f "$csv" ] && [ ! -L "$d/out" ] &&
        [ "$(stat -c '%d:%i' "$csv")" = "$inode" ] &&
        [ "$(stat -c '%d:%i' "$d/out")" = "$inode" ]
}
stop_child() {
    [ -n "$pid" ] || return 0
    kill -TERM "$pid" 2>/dev/null
    sleep 1
    if kill -0 "$pid" 2>/dev/null; then
        kill -KILL "$pid" 2>/dev/null || return 1
    fi
    wait "$pid" 2>/dev/null
    pid=
}
cleanup() {
    trap - EXIT
    ok=yes
    stop_child || ok=no
    if [ "$owned" = yes ]; then
        if identity; then rm "$csv" || ok=no; else ok=no; fi
    fi
    rm -f "$d/out" "$d/log" "$d/stop" "$d/ping" || ok=no
    rmdir "$d" || ok=no
    if [ "$ok" = yes ]; then echo ODE_CLEAN; else echo ODE_CLEANUP_FAILED; fi
}
trap cleanup EXIT
trap 'exit 0' HUP INT TERM
# Link creation is exclusive. A hard link pins the inode until cleanup so a
# truncated or replaced pathname can never cause removal of another file.
if ! : > "$d/out" || ! inode=$(stat -c '%d:%i' "$d/out") || [ -z "$inode" ]; then
    echo ODE_UNAVAILABLE
    exit 0
fi
if ! ln "$d/out" "$csv"; then
    if [ -e "$csv" ] || [ -L "$csv" ]; then echo ODE_PREEXISTING; else echo ODE_UNAVAILABLE; fi
    exit 0
fi
owned=yes
identity || exit 0
uitest uiRecord record -W false -c false > "$d/log" 2>&1 &
pid=$!
left=315
alive=15
while [ "$left" -gt 0 ] && [ "$alive" -gt 0 ]; do
    if ! kill -0 "$pid" 2>/dev/null; then
        wait "$pid" 2>/dev/null
        pid=
        echo ODE_RECORDER_EXIT
        exit 0
    fi
    identity || exit 0
    if [ -f "$d/stop" ]; then
        # The recorder defers single clicks while waiting for a double click.
        sleep 1
        stop_child || exit 0
        identity || exit 0
        size=$(stat -c '%s' "$d/out")
        if [ "$size" -gt 1048576 ]; then echo ODE_LIMIT; exit 0; fi
        echo ODE_DATA
        uitest uiRecord read && identity && echo ODE_END
        exit 0
    fi
    if [ -f "$d/ping" ]; then
        rm "$d/ping" || exit 0
        alive=15
    fi
    sleep 1
    left=$((left-1))
    alive=$((alive-1))
done
echo ODE_TIMEOUT
