#!/bin/sh
# Daily database backup, keeps 14 days. Run from the host's crontab, e.g.
#   15 4 * * * /opt/aicut/deploy/backup.sh >> /var/log/aicut-backup.log 2>&1
set -eu
umask 077
cd "$(dirname "$0")"
DIR=${AICUT_BACKUP_DIR:-/var/backups/aicut}
mkdir -p "$DIR"
FILE="$DIR/aicut-$(date +%Y%m%d-%H%M).sql.gz"
docker compose exec -T db pg_dump -U aicut -d aicut | gzip > "$FILE.part"
mv "$FILE.part" "$FILE"
find "$DIR" -name 'aicut-*.sql.gz' -mtime +14 -delete
echo "$(date '+%F %T') backup ok: $FILE ($(du -h "$FILE" | cut -f1))"
