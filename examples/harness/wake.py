"""One queued handoff, with a persistent daily request cap."""
from datetime import datetime, timezone
import fcntl
import json
import os
from pathlib import Path
import stat
from urllib.request import HTTPRedirectHandler, Request, build_opener
from uuid import uuid4

MAX_TOKENS = 256
DAILY_REQUESTS = 4
MAX_INPUT_BYTES = 1024


def reserve(directory):
    day = datetime.now(timezone.utc).date().isoformat()
    with (directory / 'budget.lock').open('a') as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        ledger = directory / 'budget.json'
        try:
            data = json.loads(ledger.read_text())
        except FileNotFoundError:
            data = {'day': day, 'requests': 0}
        count = data['requests']
        if type(count) is not int or not 0 <= count <= DAILY_REQUESTS or data['day'] > day:
            raise ValueError('invalid wake budget ledger or clock')
        if data['day'] < day:
            count = 0
        if count >= DAILY_REQUESTS:
            return False
        temporary = directory / 'budget.tmp'
        temporary.write_text(json.dumps({'day': day, 'requests': count + 1}) + '\n')
        temporary.replace(ledger)
        return True


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def handoff(prompt):
    request = Request(os.environ['HARNESS_WAKE_URL'], data=json.dumps({
        'model': os.environ['HARNESS_WAKE_MODEL'],
        'max_tokens': MAX_TOKENS,
        'messages': [
            {'role': 'system', 'content': 'Write a short handoff: changes, next steps, and blockers.'},
            {'role': 'user', 'content': prompt},
        ],
    }).encode(), headers={'Content-Type': 'application/json'})
    key = os.environ.get('HARNESS_WAKE_KEY')
    if key:
        request.add_header('Authorization', f'Bearer {key}')
    with build_opener(NoRedirect()).open(request, timeout=10) as response:
        data = response.read(65537)
    if len(data) > 65536:
        raise ValueError('response exceeds 64 KiB')
    payload = json.loads(data)
    content = payload['choices'][0]['message']['content']
    if not isinstance(content, str) or not content.strip():
        raise ValueError('model returned no handoff text')
    return content, payload.get('usage')


def main():
    directory = Path(os.environ['HARNESS_WAKE_DIR'])
    info = directory.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid() or info.st_mode & 0o077:
        raise ValueError('wake directory must be private and owned by this user')
    if (directory / 'paused').exists():
        return
    job = directory / f'claimed-{uuid4().hex}.txt'
    try:
        (directory / 'inbox.txt').rename(job)
    except FileNotFoundError:
        return
    result = {'status': 'error'}
    try:
        flags = os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW
        with os.fdopen(os.open(job, flags), 'rb') as source:
            if not stat.S_ISREG(os.fstat(source.fileno()).st_mode):
                raise ValueError('expected a regular file')
            data = source.read(MAX_INPUT_BYTES + 1)
        if not data.strip() or len(data) > MAX_INPUT_BYTES:
            raise ValueError(f'expected 1–{MAX_INPUT_BYTES} bytes of UTF-8 text')
        result['task'] = data.decode('utf-8')
        if reserve(directory):
            result['reply'], result['usage'] = handoff(result['task'])
            result['status'] = 'ok'
        else:
            result['status'] = 'budget_exhausted'
    except Exception as error:
        result['error'] = str(error)
    destination = directory / f'result-{job.stem[8:]}.json'
    temporary = destination.with_suffix('.tmp')
    temporary.write_text(json.dumps(result) + '\n', encoding='utf-8')
    temporary.rename(destination)
    if result['status'] == 'ok':
        job.unlink()
    print(f"[wake] {result['status']}: {destination.name}", flush=True)


if __name__ == '__main__':
    main()
