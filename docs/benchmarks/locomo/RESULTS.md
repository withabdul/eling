# LoCoMo Retrieval Benchmark Results (Blind Held-Out)

- **Date (UTC)**: `2026-12-08T11:42:47Z`
- **Commit**: `b99942bfbad44a1c68e442f548b745ada14aaf89`
- **Workflow Run**: https://github.com/withabdul/eling/actions/runs/48051874599
- **Inputs**: `mode=both`, `hf_model=unsloth/embeddinggemma-2-GGUF:UD-Q4_K_XL`, `embed_dims=full`, `run_sleep=false`

## Ablation: FTS5-only vs Hybrid (Cat 1-4, EmbeddingGemma-2 270M Text)

| Config | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| FTS5-only | 1536 | 0.872 | 0.921 | 0.932 | 0.961 | 0.805 | 0.815 | 0.876 | 1 |
| Hybrid (`embeddinggemma-2`) | 1536 | 0.879 | 0.944 | 0.934 | 0.977 | 0.793 | 0.826 | 0.905 | 0 |

### LoCoMo Retrieval-Only Benchmark (`none` / `none`)

- **Evaluation Type**: Retrieval-only (session-level, deterministic zero-LLM, blind held-out)
- **Config**: `provider=none`, `model=none`, `dims=full`, `sleep=false`, `top_k=50`, `samples=10`, `qa_total=1986`, `skipped_no_evidence=4`
- **Headline (Cat 1-4, n=1536)**: `any@5 = 0.932`, `any@10 = 0.961`, `cov@5 = 0.872`, `strict_all@5 = 0.815`, `strict_all@10 = 0.876`, `NDCG@5 = 0.805`, `misses@50 = 1`

| Category | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| single-hop | 841 | 0.971 | 0.988 | 0.971 | 0.988 | 0.908 | 0.971 | 0.988 | 0 |
| multi-hop | 282 | 0.624 | 0.774 | 0.894 | 0.943 | 0.578 | 0.365 | 0.582 | 1 |
| temporal | 321 | 0.906 | 0.944 | 0.922 | 0.953 | 0.822 | 0.888 | 0.931 | 0 |
| open-domain | 92 | 0.604 | 0.678 | 0.717 | 0.793 | 0.503 | 0.511 | 0.565 | 0 |
| **Overall (Cat 1-4)** | 1536 | 0.872 | 0.921 | 0.932 | 0.961 | 0.805 | 0.815 | 0.876 | 1 |
| adversarial (Cat 5, evidence) | 446 | 0.962 | 0.984 | 0.962 | 0.984 | 0.906 | 0.962 | 0.984 | 0 |
| **Overall (all with evidence)** | 1982 | 0.892 | 0.935 | 0.938 | 0.966 | 0.828 | 0.848 | 0.901 | 1 |

### LoCoMo Retrieval-Only Benchmark (`openai-compatible` / `embeddinggemma-2`)

- **Evaluation Type**: Retrieval-only (session-level, deterministic zero-LLM, blind held-out)
- **Config**: `provider=openai-compatible`, `model=embeddinggemma-2`, `dims=full`, `sleep=false`, `top_k=50`, `samples=10`, `qa_total=1986`, `skipped_no_evidence=4`
- **Headline (Cat 1-4, n=1536)**: `any@5 = 0.934`, `any@10 = 0.977`, `cov@5 = 0.879`, `strict_all@5 = 0.826`, `strict_all@10 = 0.905`, `NDCG@5 = 0.793`, `misses@50 = 0`

| Category | n | R@5 (cov@5) | R@10 (cov@10) | any@5 | any@10 | NDCG@5 | all@5 | all@10 | misses@50 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| single-hop | 841 | 0.962 | 0.992 | 0.962 | 0.992 | 0.870 | 0.962 | 0.992 | 0 |
| multi-hop | 282 | 0.653 | 0.831 | 0.897 | 0.972 | 0.603 | 0.411 | 0.660 | 0 |
| temporal | 321 | 0.923 | 0.970 | 0.935 | 0.975 | 0.827 | 0.913 | 0.966 | 0 |
| open-domain | 92 | 0.660 | 0.757 | 0.783 | 0.859 | 0.546 | 0.554 | 0.652 | 0 |
| **Overall (Cat 1-4)** | 1536 | 0.879 | 0.944 | 0.934 | 0.977 | 0.793 | 0.826 | 0.905 | 0 |
| adversarial (Cat 5, evidence) | 446 | 0.957 | 0.987 | 0.957 | 0.987 | 0.876 | 0.957 | 0.987 | 0 |
| **Overall (all with evidence)** | 1982 | 0.897 | 0.953 | 0.939 | 0.979 | 0.812 | 0.856 | 0.923 | 0 |

