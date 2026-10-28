"""Tests for cancellation of paired CDN downloads."""

import asyncio
import threading
from concurrent.futures import ThreadPoolExecutor

import pytest

from instagram import video_save
from instagram.errors import RateLimitError


@pytest.mark.asyncio
async def test_429_prevents_queued_mux_track_download(monkeypatch, tmp_path):
    loop = asyncio.get_running_loop()
    executor = ThreadPoolExecutor(max_workers=1)
    loop.set_default_executor(executor)
    original_run_in_executor = loop.run_in_executor
    second_submitted = asyncio.Event()
    release_video = threading.Event()
    calls = []
    submissions = 0

    def track_submission(executor_arg, func, *args):
        nonlocal submissions
        future = original_run_in_executor(executor_arg, func, *args)
        submissions += 1
        if submissions == 2:
            second_submitted.set()
        return future

    def download(url):
        calls.append(url)
        if url.endswith("video.mp4"):
            assert release_video.wait(timeout=2)
            raise RateLimitError(retry_after=120, url=url)
        return b"audio bytes"

    monkeypatch.setattr(loop, "run_in_executor", track_submission)
    monkeypatch.setattr(video_save, "download_bytes", download)

    task = asyncio.create_task(
        video_save.download_and_mux_av(
            "https://cdn/video.mp4",
            "https://cdn/audio.mp4",
            tmp_path / "muxed.mp4",
        )
    )
    try:
        await asyncio.wait_for(second_submitted.wait(), timeout=1)
        release_video.set()
        with pytest.raises(RateLimitError) as exc_info:
            await task
    finally:
        release_video.set()
        if not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        executor.shutdown(wait=True)

    assert exc_info.value.retry_after == 120
    assert exc_info.value.url == "https://cdn/video.mp4"
    assert calls == ["https://cdn/video.mp4"]


@pytest.mark.asyncio
async def test_mux_joins_active_track_after_sibling_429(monkeypatch, tmp_path):
    loop = asyncio.get_running_loop()
    executor = ThreadPoolExecutor(max_workers=2)
    loop.set_default_executor(executor)
    audio_started = asyncio.Event()
    video_failed = asyncio.Event()
    audio_started_thread = threading.Event()
    release_audio = threading.Event()

    def download(url):
        if url.endswith("video.mp4"):
            assert audio_started_thread.wait(timeout=2)
            loop.call_soon_threadsafe(video_failed.set)
            raise RateLimitError(retry_after=120, url=url)
        audio_started_thread.set()
        loop.call_soon_threadsafe(audio_started.set)
        assert release_audio.wait(timeout=2)
        return b"audio bytes"

    monkeypatch.setattr(video_save, "download_bytes", download)
    task = asyncio.create_task(
        video_save.download_and_mux_av(
            "https://cdn/video.mp4",
            "https://cdn/audio.mp4",
            tmp_path / "muxed.mp4",
        )
    )
    try:
        await asyncio.wait_for(audio_started.wait(), timeout=1)
        await asyncio.wait_for(video_failed.wait(), timeout=1)
        assert not task.done()
        release_audio.set()
        with pytest.raises(RateLimitError) as exc_info:
            await task
    finally:
        release_audio.set()
        if not task.done():
            task.cancel()
            await asyncio.gather(task, return_exceptions=True)
        executor.shutdown(wait=True)

    assert exc_info.value.url == "https://cdn/video.mp4"
