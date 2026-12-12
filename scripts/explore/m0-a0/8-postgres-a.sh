exec 2>&1
set -x
export LANG=en_US.utf8 PG_MAJOR=17 PG_VERSION=17.12 GOSU_VERSION=1.20 PGDATA=/var/lib/postgresql/data
cd /
POSTGRES_PASSWORD=a0-throwaway docker-entrypoint.sh postgres -c listen_addresses=127.0.0.1 -c port=55432 -c max_connections=10 >/root/pg.log 2>&1 &
sleep 40
tail -30 /root/pg.log
PGPASSWORD=a0-throwaway psql -h 127.0.0.1 -p 55432 -U postgres -c 'create table t(x int); insert into t values (1);'; echo "exit=$?"
kill -INT "$(head -1 "$PGDATA/postmaster.pid")"; wait; echo "exit=$?"
tail -5 /root/pg.log
