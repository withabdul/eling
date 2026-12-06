# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T13:58:09Z`
- **Commit**: `04c3b39e3f589786d088c5523a96c141fdd111d0`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47657849708
- **Inputs**: `mode=fts-only`, `limit=500`, `shards=1`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

### LongMemEval Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.844`, `coverage@5 = 0.921`, `recall_all@10 = 0.920`, `any@5 = 0.980`, `NDCG@5 = 0.900`, `misses@50 = 9`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 0.993 | 1.000 | 1.000 | 0.991 | 0.986 | 0.986 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.981 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.867 | 0.900 | 0.867 | 0.900 | 0.714 | 0.867 | 0.900 | 0 |
| temporal-reasoning | 127 | 0.880 | 0.946 | 0.976 | 0.984 | 0.848 | 0.756 | 0.906 | 2 |
| multi-session | 121 | 0.888 | 0.938 | 0.983 | 0.992 | 0.883 | 0.744 | 0.860 | 5 |
| **Overall (non-abstention)** | 470 | 0.929 | 0.962 | 0.981 | 0.987 | 0.906 | 0.857 | 0.930 | 7 |
| **Abstention** | 30 | 0.797 | 0.897 | 0.967 | 1.000 | 0.797 | 0.633 | 0.767 | 2 |
| **Overall (full)** | 500 | 0.921 | 0.958 | 0.980 | 0.988 | 0.900 | 0.844 | 0.920 | 9 |

