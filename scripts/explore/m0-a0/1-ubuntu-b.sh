exec 2>&1
set -x
curl --version | head -1
echo "exit=$?"
