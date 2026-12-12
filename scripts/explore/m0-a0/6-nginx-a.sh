exec 2>&1
set -x
export NGINX_VERSION=1.30.8 PKG_RELEASE=1 DYNPKG_RELEASE=1 NJS_VERSION=1.0.2 NJS_RELEASE=1 ACME_VERSION=0.4.2
cd /
timeout 10 /docker-entrypoint.sh nginx -g 'daemon off;'; echo "exit=$?"
sed -i 's/listen  *80;/listen 127.0.0.1:8080;/; /listen  *\[::\]:80;/d' /etc/nginx/conf.d/default.conf
sed -i 's/^worker_processes .*/worker_processes 1;/' /etc/nginx/nginx.conf
grep -n listen /etc/nginx/conf.d/default.conf
/docker-entrypoint.sh nginx -g 'daemon off;' >/root/nginx.log 2>&1 &
sleep 3
wget -qO- http://127.0.0.1:8080/ | head -3; echo "exit=$?"
nginx -g 'daemon off;'; echo "exit=$?"
kill -QUIT "$(cat /run/nginx.pid)"; wait; echo "exit=$?"
tail -5 /root/nginx.log
