# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-06T15:38:27Z`
- **Commit**: `7c302bcafa00b9c4df44b7bf65d7baed8ec84dff`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47662383140
- **Inputs**: `mode=both`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

## Ablation: FTS5-only vs Hybrid (EmbeddingGemma-2 270M Text)

| Config | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| FTS5-only | 0.924 | 0.959 | 0.98 | 0.988 | 0.903 | 0.85 | 0.92 | 9 |
| Hybrid (`embeddinggemma-2`) | 0.963 | 0.986 | 0.994 | 0.998 | 0.948 | 0.92 | 0.968 | 0 |

### LongMemEval Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.850`, `coverage@5 = 0.924`, `recall_all@10 = 0.920`, `any@5 = 0.980`, `NDCG@5 = 0.903`, `misses@50 = 9`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 0.993 | 1.000 | 1.000 | 0.991 | 0.986 | 0.986 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.983 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.867 | 0.900 | 0.867 | 0.900 | 0.718 | 0.867 | 0.900 | 0 |
| temporal-reasoning | 127 | 0.880 | 0.944 | 0.969 | 0.984 | 0.850 | 0.764 | 0.898 | 2 |
| multi-session | 121 | 0.892 | 0.949 | 0.983 | 0.992 | 0.889 | 0.752 | 0.876 | 5 |
| **Overall (non-abstention)** | 470 | 0.930 | 0.964 | 0.979 | 0.987 | 0.909 | 0.862 | 0.932 | 7 |
| **Abstention** | 30 | 0.831 | 0.881 | 1.000 | 1.000 | 0.808 | 0.667 | 0.733 | 2 |
| **Overall (full)** | 500 | 0.924 | 0.959 | 0.980 | 0.988 | 0.903 | 0.850 | 0.920 | 9 |

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.920`, `coverage@5 = 0.963`, `recall_all@10 = 0.968`, `any@5 = 0.994`, `NDCG@5 = 0.948`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 1.000 | 1.000 | 1.000 | 0.989 | 0.986 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.992 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.967 | 1.000 | 0.967 | 1.000 | 0.923 | 0.967 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.920 | 0.967 | 0.984 | 0.992 | 0.902 | 0.835 | 0.929 | 0 |
| multi-session | 121 | 0.964 | 0.981 | 1.000 | 1.000 | 0.944 | 0.909 | 0.950 | 0 |
| **Overall (non-abstention)** | 470 | 0.966 | 0.986 | 0.994 | 0.998 | 0.952 | 0.928 | 0.968 | 0 |
| **Abstention** | 30 | 0.908 | 0.983 | 1.000 | 1.000 | 0.884 | 0.800 | 0.967 | 0 |
| **Overall (full)** | 500 | 0.963 | 0.986 | 0.994 | 0.998 | 0.948 | 0.920 | 0.968 | 0 |

