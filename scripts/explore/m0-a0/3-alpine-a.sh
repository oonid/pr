exec 2>&1
set -x
echo persist > /root/a0
apk add --no-cache htop; echo "exit=$?"
