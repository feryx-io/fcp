from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="ProcessUsage")



@_attrs_define
class ProcessUsage:
    """ What a process uses (`docs/SNMP.md` §2.4), read from `/proc/self` and
    its cgroup on each beat.

        Attributes:
            cpu_percent (int): CPU used since the last beat, in percent of one CPU: 250 is two and
                a half CPUs busy.
            cpus (int): The CPUs it may use: the machine's, or fewer under a cgroup quota.
            rss_bytes (int): Resident memory, in bytes.
            open_fds (int): File descriptors open, and the most it may open.
            threads (int):
            tasks (int): Tokio's live tasks, and tasks waiting in its global queue.
            queue_depth (int):
            memory_limit_bytes (int | None | Unset): The memory it may use: its cgroup's limit, else the machine's.
            max_fds (int | None | Unset):
     """

    cpu_percent: int
    cpus: int
    rss_bytes: int
    open_fds: int
    threads: int
    tasks: int
    queue_depth: int
    memory_limit_bytes: int | None | Unset = UNSET
    max_fds: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        cpu_percent = self.cpu_percent

        cpus = self.cpus

        rss_bytes = self.rss_bytes

        open_fds = self.open_fds

        threads = self.threads

        tasks = self.tasks

        queue_depth = self.queue_depth

        memory_limit_bytes: int | None | Unset
        if isinstance(self.memory_limit_bytes, Unset):
            memory_limit_bytes = UNSET
        else:
            memory_limit_bytes = self.memory_limit_bytes

        max_fds: int | None | Unset
        if isinstance(self.max_fds, Unset):
            max_fds = UNSET
        else:
            max_fds = self.max_fds


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "cpu_percent": cpu_percent,
            "cpus": cpus,
            "rss_bytes": rss_bytes,
            "open_fds": open_fds,
            "threads": threads,
            "tasks": tasks,
            "queue_depth": queue_depth,
        })
        if memory_limit_bytes is not UNSET:
            field_dict["memory_limit_bytes"] = memory_limit_bytes
        if max_fds is not UNSET:
            field_dict["max_fds"] = max_fds

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        cpu_percent = d.pop("cpu_percent")

        cpus = d.pop("cpus")

        rss_bytes = d.pop("rss_bytes")

        open_fds = d.pop("open_fds")

        threads = d.pop("threads")

        tasks = d.pop("tasks")

        queue_depth = d.pop("queue_depth")

        def _parse_memory_limit_bytes(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        memory_limit_bytes = _parse_memory_limit_bytes(d.pop("memory_limit_bytes", UNSET))


        def _parse_max_fds(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        max_fds = _parse_max_fds(d.pop("max_fds", UNSET))


        process_usage = cls(
            cpu_percent=cpu_percent,
            cpus=cpus,
            rss_bytes=rss_bytes,
            open_fds=open_fds,
            threads=threads,
            tasks=tasks,
            queue_depth=queue_depth,
            memory_limit_bytes=memory_limit_bytes,
            max_fds=max_fds,
        )


        process_usage.additional_properties = d
        return process_usage

    @property
    def additional_keys(self) -> list[str]:
        return list(self.additional_properties.keys())

    def __getitem__(self, key: str) -> Any:
        return self.additional_properties[key]

    def __setitem__(self, key: str, value: Any) -> None:
        self.additional_properties[key] = value

    def __delitem__(self, key: str) -> None:
        del self.additional_properties[key]

    def __contains__(self, key: str) -> bool:
        return key in self.additional_properties
