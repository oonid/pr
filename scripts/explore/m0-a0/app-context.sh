echo "### context"
cat /proc/self/attr/current; echo
grep -E '^(NoNewPrivs|Seccomp|Seccomp_filters):' /proc/self/status
