"""Package the two native release binaries locally. Does not install or upload."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess as sp
import tarfile
import tempfile

from check_composition import NEW, measure


def checksum(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def verify(archive, digest, name):
    if checksum(archive) != digest:
        raise ValueError('SHA-256 mismatch')
    with tempfile.TemporaryDirectory(prefix='rush-package-') as tmp:
        root = Path(tmp).resolve()
        with tarfile.open(archive) as package:
            for member in package:
                target = root / member.name
                if not member.isfile() or not target.resolve().is_relative_to(root / name):
                    raise ValueError(f'unexpected member {member.name}')
                target.parent.mkdir(parents=True, exist_ok=True)
                with package.extractfile(member) as src, target.open('xb') as out:
                    shutil.copyfileobj(src, out)
                target.chmod(member.mode & 0o755)
        folder = root / name
        if (folder / 'LICENSE.rustyline').read_bytes() != Path('vendor/rustyline/LICENSE').read_bytes():
            raise ValueError('missing or changed Rustyline license')
        for binary in ['rush', 'rush-migrate']:
            if checksum(folder / 'bin' / binary) != checksum(Path('target/release') / binary):
                raise ValueError('packaged executable changed')
        rush = folder / 'bin/rush'
        measure(root/'aggregate', rush, NEW)
        env = dict(HOME=str(root), TMPDIR=str(root), PATH='/usr/bin:/bin', LC_ALL='C')
        def run(*args):
            return sp.run(args, cwd=root, env=env, stdin=sp.DEVNULL, check=True,
                          timeout=10, capture_output=True).stdout
        source = root/'example.sh'
        source.write_text('echo packaged\n')
        migrated = root/'example.rush'
        migrated.write_bytes(run(folder/'bin/rush-migrate', '--emit', source))
        if run(rush, migrated) != b'packaged\n':
            raise ValueError('migration smoke test')
        example = root/'call.rush'
        example.write_text("fn pass {\ncat\nreturn 23\n}\nlet r = printf 'ok' | pass\nprintf '%s:%s' $r.text() $r.status\n")
        run(rush, '--check', example)
        if run(rush, example) != b'ok:23':
            raise ValueError('function smoke test')
    assert not root.exists()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--revision', help='full git SHA of isolated source export')
    args = parser.parse_args()
    revision = args.revision or sp.check_output(['git','rev-parse','HEAD'], text=True).strip()
    if not re.fullmatch('[0-9a-f]{40}', revision):
        parser.error('invalid revision')
    if not args.revision and sp.call(['git','diff','--quiet','HEAD','--','src','vendor','build.rs','Cargo.toml','Cargo.lock','docs','README.md','LICENSE','tools']):
        parser.error('commit the source before packaging')
    sp.run(['cargo','build','--bins','--locked','--release','--offline','-j','2'],check=True)
    system = {'Darwin':'macos', 'Linux':'linux'}[platform.system()]
    arch = platform.machine().lower()
    name = f'rush-{revision[:12]}-{system}-{arch}'
    destination = Path('target/dist')
    destination.mkdir(parents=True,exist_ok=True)
    with tempfile.TemporaryDirectory(dir=destination, prefix='package-') as tmp:
        work = Path(tmp)
        archive = work / (name+'.tar.gz')
        metadata = work/'BUILD.txt'
        metadata.write_text(revision+'\n'+sp.check_output(['rustc','-vV'],text=True))
        def clean(info):
            info.uid = info.gid = 0
            info.uname = info.gname = ''
            info.mtime = 0
            info.pax_headers.clear()
            return info
        with tarfile.open(archive, 'w:gz') as package:
            for binary in ['rush', 'rush-migrate']:
                package.add(Path('target/release')/binary, f'{name}/bin/{binary}', filter=clean)
            package.add('vendor/rustyline/LICENSE', f'{name}/LICENSE.rustyline', filter=clean)
            for doc in [Path('LICENSE'), Path('README.md'), *sorted(Path('docs').glob('*.md')), *sorted(Path('docs').glob('*.tsv'))]:
                package.add(doc, f'{name}/{doc}', filter=clean)
            package.add(metadata, f'{name}/BUILD.txt', filter=clean)
        digest = checksum(archive)
        verify(archive, digest, name)
        check = work / (archive.name+'.sha256')
        check.write_text(f'{digest}  {archive.name}\n')
        # Never replace an existing distribution, even on a repeated run.
        if any((destination / f.name).exists() for f in [archive,check]):
            raise FileExistsError(f'{name}: distribution already exists')
        for f in [archive, check]:
            os.link(f, destination / f.name)
        print('PASS extracted binaries, migration, aggregate and function stage:', digest, destination/archive.name)


if __name__ == '__main__':
    main()
