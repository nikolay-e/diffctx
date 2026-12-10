from __future__ import annotations

from pathlib import Path

import pygit2

_SIGNATURE = pygit2.Signature("Test", "test@test.com")


class Pygit2Repo:
    def __init__(self, path: Path) -> None:
        self.path = path
        path.mkdir(parents=True, exist_ok=True)
        self._repo = pygit2.init_repository(str(path))
        self._repo.config["user.name"] = "Test"
        self._repo.config["user.email"] = "test@test.com"

    def add_file(self, rel_path: str, content: str) -> Path:
        file_path = self.path / rel_path
        file_path.parent.mkdir(parents=True, exist_ok=True)
        # newline="": the bytes a test declares are the bytes on disk; a Windows
        # text write turned every LF into CRLF and moved every size boundary.
        file_path.write_text(content, encoding="utf-8", newline="")
        return file_path

    def add_file_binary(self, rel_path: str, data: bytes) -> Path:
        file_path = self.path / rel_path
        file_path.parent.mkdir(parents=True, exist_ok=True)
        file_path.write_bytes(data)
        return file_path

    def remove_file(self, rel_path: str) -> None:
        file_path = self.path / rel_path
        if file_path.exists():
            file_path.unlink()

    def stage_file(self, rel_path: str) -> None:
        self._repo.index.read()
        self._repo.index.add(rel_path)
        self._repo.index.write()

    def commit(self, message: str) -> str:
        self._repo.index.read()
        self._repo.index.add_all()
        self._repo.index.write()
        tree_oid = self._repo.index.write_tree()

        try:
            parent = self._repo.head.peel(pygit2.Commit)
            parents = [parent.id]
        except pygit2.GitError:
            parents = []

        oid = self._repo.create_commit(
            "refs/heads/main" if not parents else "HEAD",
            _SIGNATURE,
            _SIGNATURE,
            message,
            tree_oid,
            parents,
        )

        if not parents:
            self._repo.set_head(self._repo.references["refs/heads/main"].target)

        return str(oid)
