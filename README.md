# 115 Cookie Scanner

轻量自托管的 115 网盘扫码获取 Cookie 工具（FastAPI 后端代理 + 原生前端）。

## 本地运行

```bash
pip install -r requirements.txt
uvicorn main:app --host 0.0.0.0 --port 8080
```

## Docker 部署

```bash
docker build -t local/115-cookie-scanner:latest .
docker run -d --name 115-cookie-scanner -p 40115:8080 -e UPSTREAM_TIMEOUT=12 local/115-cookie-scanner:latest
```

## 环境变量

- `PORT`：服务监听端口（默认 `8080`）
- `UPSTREAM_TIMEOUT`：请求 115 上游接口超时时间（秒，默认 `12`）
