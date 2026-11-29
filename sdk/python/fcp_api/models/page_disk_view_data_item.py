from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.disk_level import DiskLevel
from ..types import UNSET, Unset
from typing import cast






T = TypeVar("T", bound="PageDiskViewDataItem")



@_attrs_define
class PageDiskViewDataItem:
    """ One filesystem on one host, with every service that writes to it.

        Attributes:
            id (str): `<site>/<host>/<device>`.
            host (str):
            total_bytes (int):
            used_bytes (int):
            free_bytes (int):
            used_percent (int):
            level (DiskLevel): How full a disk is against the levels.
            services (list[str]): The services writing to it, by id.
            dirs (list[str]): Their directories on it, `key=path`.
            site_id (None | str | Unset):
            mount (None | str | Unset):
            free_inodes (int | None | Unset):
     """

    id: str
    host: str
    total_bytes: int
    used_bytes: int
    free_bytes: int
    used_percent: int
    level: DiskLevel
    services: list[str]
    dirs: list[str]
    site_id: None | str | Unset = UNSET
    mount: None | str | Unset = UNSET
    free_inodes: int | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        host = self.host

        total_bytes = self.total_bytes

        used_bytes = self.used_bytes

        free_bytes = self.free_bytes

        used_percent = self.used_percent

        level = self.level.value

        services = self.services



        dirs = self.dirs



        site_id: None | str | Unset
        if isinstance(self.site_id, Unset):
            site_id = UNSET
        else:
            site_id = self.site_id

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


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "host": host,
            "total_bytes": total_bytes,
            "used_bytes": used_bytes,
            "free_bytes": free_bytes,
            "used_percent": used_percent,
            "level": level,
            "services": services,
            "dirs": dirs,
        })
        if site_id is not UNSET:
            field_dict["site_id"] = site_id
        if mount is not UNSET:
            field_dict["mount"] = mount
        if free_inodes is not UNSET:
            field_dict["free_inodes"] = free_inodes

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        host = d.pop("host")

        total_bytes = d.pop("total_bytes")

        used_bytes = d.pop("used_bytes")

        free_bytes = d.pop("free_bytes")

        used_percent = d.pop("used_percent")

        level = DiskLevel(d.pop("level"))




        services = cast(list[str], d.pop("services"))


        dirs = cast(list[str], d.pop("dirs"))


        def _parse_site_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        site_id = _parse_site_id(d.pop("site_id", UNSET))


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


        page_disk_view_data_item = cls(
            id=id,
            host=host,
            total_bytes=total_bytes,
            used_bytes=used_bytes,
            free_bytes=free_bytes,
            used_percent=used_percent,
            level=level,
            services=services,
            dirs=dirs,
            site_id=site_id,
            mount=mount,
            free_inodes=free_inodes,
        )


        page_disk_view_data_item.additional_properties = d
        return page_disk_view_data_item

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
