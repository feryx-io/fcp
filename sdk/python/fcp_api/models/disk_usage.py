from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="DiskUsage")



@_attrs_define
class DiskUsage:
    """ One filesystem a service writes to, as it measured it.

        Attributes:
            device (int): The filesystem's device number on its host, to group by.
            total_bytes (int):
            used_bytes (int):
            free_bytes (int): What an unprivileged writer may still use.
            mount (None | str | Unset): Where it is mounted, when the node could tell.
            free_inodes (int | None | Unset):
            dirs (list[str] | Unset): The directories on it, as `key=path` (`recording_dir=/app/data/recordings`).
     """

    device: int
    total_bytes: int
    used_bytes: int
    free_bytes: int
    mount: None | str | Unset = UNSET
    free_inodes: int | None | Unset = UNSET
    dirs: list[str] | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        device = self.device

        total_bytes = self.total_bytes

        used_bytes = self.used_bytes

        free_bytes = self.free_bytes

        mount: None | str | Unset
        if isinstance(self.mount, Unset):
            mount = UNSET
        else:
            mount = self.mount

        free_inodes: int | None | Unset
        if isinstance(self.free_inodes, Unset):
            free_inodes = UNSET
        else:
            free_inodes = self.free_inodes

        dirs: list[str] | Unset = UNSET
        if not isinstance(self.dirs, Unset):
            dirs = self.dirs




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "device": device,
            "total_bytes": total_bytes,
            "used_bytes": used_bytes,
            "free_bytes": free_bytes,
        })
        if mount is not UNSET:
            field_dict["mount"] = mount
        if free_inodes is not UNSET:
            field_dict["free_inodes"] = free_inodes
        if dirs is not UNSET:
            field_dict["dirs"] = dirs

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        device = d.pop("device")

        total_bytes = d.pop("total_bytes")

        used_bytes = d.pop("used_bytes")

        free_bytes = d.pop("free_bytes")

        def _parse_mount(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        mount = _parse_mount(d.pop("mount", UNSET))


        def _parse_free_inodes(data: object) -> int | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(int | None | Unset, data)

        free_inodes = _parse_free_inodes(d.pop("free_inodes", UNSET))


        dirs = cast(list[str], d.pop("dirs", UNSET))


        disk_usage = cls(
            device=device,
            total_bytes=total_bytes,
            used_bytes=used_bytes,
            free_bytes=free_bytes,
            mount=mount,
            free_inodes=free_inodes,
            dirs=dirs,
        )


        disk_usage.additional_properties = d
        return disk_usage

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
