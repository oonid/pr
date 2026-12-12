exec 2>&1
set -x
export LANG=C.UTF-8 PYTHON_VERSION=3.13.18
cd /
python3 -c 'import json, sqlite3, ssl, sys, os; print(sys.version.split()[0], os.getcwd(), os.environ["LANG"])'; echo "exit=$?"
python3 -c 'raise SystemExit(7)'; echo "exit=$?"
