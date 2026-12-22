# 115 Cookie Scanner

轻量、无状态的 115 网盘扫码获取 Cookie 工具（Rust Axum 单二进制 + 内嵌原生前端）。

## 为什么需要一层代理

115 的扫码接口（`qrcodeapi.115.com` 与 `passportapi.115.com`）未返回浏览器 CORS 响应头（预检 `OPTIONS` 直接 `302`），纯静态网页无法在浏览器中直接请求。

## 隐私与零存储承诺

- 仅在内存中转发扫码请求以绕过浏览器 CORS 限制
- **不记录访问日志**（不打印请求路径、参数或 Cookie）
- **不留存上游 Cookie**（HTTP 客户端关闭 Cookie Store，无跨用户状态）
- **不落盘保存任何数据**，前端静态资源编译期打包进单二进制文件
- 源码完全公开，欢迎审查或自行部署

## 本地运行

```bash
cargo run --release
```

## Docker 部署

```bash
docker build -t local/115-cookie-scanner:latest .
docker run -d --name 115-cookie-scanner -p 40115:8080 -e UPSTREAM_TIMEOUT=12 -e STATUS_TIMEOUT=35 local/115-cookie-scanner:latest
```

## 环境变量

- `PORT`：服务监听端口（默认 `8080`）
- `UPSTREAM_TIMEOUT`：常规上游请求超时时间（秒，默认 `12`）
- `STATUS_TIMEOUT`：长轮询扫码状态超时时间（秒，默认 `max(UPSTREAM_TIMEOUT, 35)`）
