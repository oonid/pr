exec 2>&1
set -x
export NODE_VERSION=22.23.5 YARN_VERSION=1.22.22
cd /
docker-entrypoint.sh node -e 'console.log(process.version)'; echo "exit=$?"
time node -e 'let s=0;for(let i=0;i<1e8;i++)s+=i;console.log(s)'; echo "exit=$?"
time node --jitless -e 'let s=0;for(let i=0;i<1e8;i++)s+=i;console.log(s)'; echo "exit=$?"
