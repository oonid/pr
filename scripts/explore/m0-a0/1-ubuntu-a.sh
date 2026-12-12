exec 2>&1
set -x
apt-get update && apt-get install -y --no-install-recommends curl
echo "exit=$?"
id
uname -r
echo "$PATH"
