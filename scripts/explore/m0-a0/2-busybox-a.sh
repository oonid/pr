exec 2>&1
set -x
/bin/busybox printf '%s' ok; echo " exit=$?"
sh -c 'exit 7'; echo "exit=$?"
/bin/busybox printf '%s' ok </dev/null >/root/out; echo "exit=$?"; cat /root/out; echo
