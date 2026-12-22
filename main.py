from __future__ import annotations

import asyncio
import base64
import os
import time
from http.cookiejar import CookieJar, DefaultCookiePolicy
from typing import Any

import httpx
from fastapi import FastAPI, HTTPException, Query
from fastapi.responses import FileResponse, JSONResponse
from fastapi.staticfiles import StaticFiles
from pydantic import BaseModel

APP_NAME = "115 Cookie Scanner"
QRCODE_BASE = "https://qrcodeapi.115.com"
PASSPORT_BASE = "https://passportapi.115.com"
DEFAULT_TIMEOUT = float(os.getenv("UPSTREAM_TIMEOUT", "12"))

APP_TYPES = {
    "web",
    "android",
    "115android",
    "ios",
    "115ipad",
    "tv",
    "alipaymini",
    "wechatmini",
    "qandroid",
    "115ios",
}

app = FastAPI(title=APP_NAME)
class RejectCookies(DefaultCookiePolicy):
    """Never retain or replay upstream cookies, including across redirects."""
    def set_ok(self, cookie, request):
        return False

    def return_ok(self, cookie, request):
        return False


@app.middleware("http")
async def privacy_headers(request, call_next):
    response = await call_next(request)
    response.headers["Cache-Control"] = "no-store, private, max-age=0"
    response.headers["Pragma"] = "no-cache"
    response.headers["Referrer-Policy"] = "no-referrer"
    return response


class TokenRequest(BaseModel):
    app: str = "android"


class ResultRequest(BaseModel):
    uid: str
    app: str = "android"


def new_upstream_client() -> httpx.AsyncClient:
    # A fresh client for every attempt; no global jar or cross-user state.
    return httpx.AsyncClient(
        timeout=DEFAULT_TIMEOUT,
        cookies=CookieJar(policy=RejectCookies()),
        headers={
            "User-Agent": "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1",
            "Accept": "application/json, text/plain, */*",
        },
        follow_redirects=True,
    )


def upstream_error(exc: Exception) -> HTTPException:
    detail = exc.__class__.__name__  # Do not expose upstream URLs or login tokens
    return HTTPException(status_code=502, detail=f"115 上游请求失败：{detail}")


async def fetch_upstream_response(method: str, url: str, *, retries: int = 2, **kwargs: Any) -> httpx.Response:
    last_exc: Exception | None = None
    for attempt in range(retries + 1):
        try:
            async with new_upstream_client() as http:
                resp = await http.request(method, url, **kwargs)
                resp.raise_for_status()
                return resp
        except Exception as exc:  # noqa: BLE001
            last_exc = exc
            if attempt < retries:
                await asyncio.sleep(0.35 * (attempt + 1))
    raise upstream_error(last_exc or RuntimeError("unknown upstream error"))


async def fetch_upstream_json(method: str, url: str, *, retries: int = 2, **kwargs: Any) -> Any:
    resp = await fetch_upstream_response(method, url, retries=retries, **kwargs)
    return resp.json()


@app.get("/api/health")
async def health() -> dict[str, Any]:
    return {"ok": True, "name": APP_NAME, "time": int(time.time())}


@app.post("/api/qrcode/token")
async def qrcode_token(payload: TokenRequest = TokenRequest()) -> JSONResponse:
    if payload.app not in APP_TYPES:
        raise HTTPException(status_code=400, detail="Unsupported app type")

    data = await fetch_upstream_json(
        "GET", f"{QRCODE_BASE}/api/1.0/{payload.app}/1.0/token/"
    )
    qr_text = data.get("data", {}).get("qrcode")
    uid = data.get("data", {}).get("uid")
    if not uid:
        raise HTTPException(status_code=502, detail="115 返回的二维码 token 缺少 uid")

    # 参考 115不大助手：所有 app 类型均以其各自 token 取状态/结果，
    # 二维码图片则通过 web qrcode 图片端点按 uid 获取。TV token 本身没有
    # qrcode 字段，不能把“缺字段”误判成无法扫码。
    if not qr_text:
        qr_text = f"https://115.com/scan/dg-{uid}"
        data["data"]["qrcode"] = qr_text
    qr_response = await fetch_upstream_response(
        "GET", f"{QRCODE_BASE}/api/1.0/web/1.0/qrcode", params={"uid": uid}
    )
    content_type = qr_response.headers.get("content-type", "image/png").split(";", 1)[0]
    data["data"]["qrcode_png"] = (
        f"data:{content_type};base64,"
        + base64.b64encode(qr_response.content).decode("ascii")
    )
    return JSONResponse(data)


@app.get("/api/qrcode/status")
async def qrcode_status(
    uid: str = Query(..., min_length=1),
    time_: str = Query(..., alias="time", min_length=1),
    sign: str = Query(..., min_length=1),
) -> JSONResponse:
    data = await fetch_upstream_json(
        "GET",
        f"{QRCODE_BASE}/get/status/",
        params={"uid": uid, "time": time_, "sign": sign},
        headers={"Referer": "https://115.com/"},
        retries=1,
        timeout=8.0,
    )
    return JSONResponse(data)


@app.post("/api/qrcode/result")
async def qrcode_result(payload: ResultRequest) -> JSONResponse:
    if payload.app not in APP_TYPES:
        raise HTTPException(status_code=400, detail="Unsupported app type")

    resp = await fetch_upstream_response(
        "POST",
        f"{PASSPORT_BASE}/app/1.0/{payload.app}/1.0/login/qrcode/",
        retries=0,  # Do not replay a potentially successful login after a timeout.
        data={"app": payload.app, "account": payload.uid},
        headers={
            "Content-Type": "application/x-www-form-urlencoded",
            "Origin": "https://115.com",
            "Referer": "https://115.com/",
        },
    )
    data = resp.json()
    if not isinstance(data, dict):
        raise HTTPException(status_code=502, detail="115 返回了无法识别的登录结果")
    if not data.get("data", {}).get("cookie"):
        cookie_pairs = [
            f"{cookie.name}={cookie.value}"
            for cookie in resp.cookies.jar
            if cookie.name and cookie.value
        ]
        if cookie_pairs:
            data.setdefault("data", {})["cookie_header"] = "; ".join(cookie_pairs)
    return JSONResponse(data)


app.mount("/static", StaticFiles(directory="static"), name="static")


@app.get("/{path:path}")
async def index(path: str) -> FileResponse:
    return FileResponse("templates/index.html")


@app.head("/{path:path}")
async def index_head(path: str) -> FileResponse:
    return FileResponse("templates/index.html")
