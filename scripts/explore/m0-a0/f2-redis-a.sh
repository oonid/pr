exec 2>&1
set -x
export REDIS_VERSION=7.4.12
ls -lan /data
cd /data
docker-entrypoint.sh redis-server --bind 127.0.0.1 --port 6380 --save 1 1 >/root/redis.log 2>&1 &
sleep 5
redis-cli -p 6380 ping
redis-cli -p 6380 set a0 kept
sleep 3
redis-cli -p 6380 shutdown
wait; echo "exit=$?"
tail -20 /root/redis.log
ls -lan /data
