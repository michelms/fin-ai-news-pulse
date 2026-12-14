AUTO_INGEST=0 MARKET_DATA_ENABLED=0 LLM_PROVIDER=none \
  .venv/bin/fin-ai-news-pulse serve >/tmp/pulse_py.log 2>&1 &
PID=$!
for _ in $(seq 1 40); do curl -sf http://127.0.0.1:8000/health >/dev/null && break; sleep 0.25; done

echo -e "\n--- oha: /news/feed (JSON + SQLite) ---" | tee -a bench/results/python_baseline.txt
oha --no-tui -z 10s -c 50 http://127.0.0.1:8000/news/feed | tee -a bench/results/python_baseline.txt
kill $PID