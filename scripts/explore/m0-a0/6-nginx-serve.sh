exec 2>&1
set -x
export NGINX_VERSION=1.30.8 PKG_RELEASE=1 DYNPKG_RELEASE=1 NJS_VERSION=1.0.2 NJS_RELEASE=1 ACME_VERSION=0.4.2
cd /
/docker-entrypoint.sh nginx -g 'daemon off;' >/root/nginx.log 2>&1 &
sleep 3
wget -qO- http://127.0.0.1:8080/ | head -3; echo "exit=$?"
sleep 30
kill -QUIT "$(cat /run/nginx.pid)"; wait; echo "exit=$?"
