exec 2>&1
set -x
wget -qO- http://127.0.0.1:8080/ | head -3; echo "exit=$?"
