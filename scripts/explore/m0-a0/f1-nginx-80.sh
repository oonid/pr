exec 2>&1
set -x
cat /proc/sys/net/ipv4/ip_unprivileged_port_start
for addr in 127.0.0.1:80 80 127.0.0.1:1023 127.0.0.1:1024; do
    printf 'pid /root/f1.pid;\nerror_log /root/f1.err;\nevents {}\nhttp { access_log off; server { listen %s; } }\n' "$addr" >/root/f1.conf
    : >/root/f1.err
    timeout 5 nginx -c /root/f1.conf -g 'daemon off;'
    echo "listen $addr: exit=$?"
    cat /root/f1.err
done
