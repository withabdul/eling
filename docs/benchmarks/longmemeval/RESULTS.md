# LongMemEval-S Retrieval Benchmark Results

- **Date (UTC)**: `2026-12-07T02:12:22Z`
- **Commit**: `e5de11b0e4c8a5532b771a6fd53042cdec7c84fe`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/47733797543
- **Inputs**: `mode=both`, `limit=500`, `shards=20`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

## Ablation: FTS5-only vs Hybrid (EmbeddingGemma-2 270M Text)

| Config | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| FTS5-only | 0.929 | 0.962 | 0.98 | 0.99 | 0.911 | 0.854 | 0.922 | 10 |
| Hybrid (`embeddinggemma-2`) | 0.977 | 0.992 | 0.996 | 0.998 | 0.959 | 0.946 | 0.984 | 0 |

### LongMemEval Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.854`, `coverage@5 = 0.929`, `recall_all@10 = 0.922`, `any@5 = 0.980`, `NDCG@5 = 0.911`, `misses@50 = 10`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 0.993 | 0.993 | 1.000 | 1.000 | 0.991 | 0.986 | 0.986 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 0.984 | 1.000 | 0.984 | 1.000 | 0.975 | 0.984 | 1.000 | 0 |
| single-session-preference | 30 | 0.933 | 0.933 | 0.933 | 0.933 | 0.784 | 0.933 | 0.933 | 0 |
| temporal-reasoning | 127 | 0.889 | 0.946 | 0.969 | 0.984 | 0.868 | 0.772 | 0.898 | 3 |
| multi-session | 121 | 0.892 | 0.949 | 0.975 | 0.992 | 0.890 | 0.752 | 0.876 | 5 |
| **Overall (non-abstention)** | 470 | 0.935 | 0.967 | 0.979 | 0.989 | 0.918 | 0.866 | 0.934 | 8 |
| **Abstention** | 30 | 0.831 | 0.881 | 1.000 | 1.000 | 0.805 | 0.667 | 0.733 | 2 |
| **Overall (full)** | 500 | 0.929 | 0.962 | 0.980 | 0.990 | 0.911 | 0.854 | 0.922 | 10 |

### LongMemEval Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only, deterministic zero-LLM
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `N=500`
- **Strict-family headline (full 500)**: `recall_all@5 = 0.946`, `coverage@5 = 0.977`, `recall_all@10 = 0.984`, `any@5 = 0.996`, `NDCG@5 = 0.959`, `misses@50 = 0`

| Question type | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| knowledge-update | 72 | 1.000 | 1.000 | 1.000 | 1.000 | 0.994 | 1.000 | 1.000 | 0 |
| single-session-assistant | 56 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 1.000 | 0 |
| single-session-user | 64 | 1.000 | 1.000 | 1.000 | 1.000 | 0.990 | 1.000 | 1.000 | 0 |
| single-session-preference | 30 | 0.967 | 1.000 | 0.967 | 1.000 | 0.909 | 0.967 | 1.000 | 0 |
| temporal-reasoning | 127 | 0.947 | 0.979 | 0.992 | 0.992 | 0.926 | 0.874 | 0.961 | 0 |
| multi-session | 121 | 0.978 | 0.994 | 1.000 | 1.000 | 0.959 | 0.942 | 0.983 | 0 |
| **Overall (non-abstention)** | 470 | 0.978 | 0.993 | 0.996 | 0.998 | 0.961 | 0.949 | 0.985 | 0 |
| **Abstention** | 30 | 0.958 | 0.983 | 1.000 | 1.000 | 0.920 | 0.900 | 0.967 | 0 |
| **Overall (full)** | 500 | 0.977 | 0.992 | 0.996 | 0.998 | 0.959 | 0.946 | 0.984 | 0 |

