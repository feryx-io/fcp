from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset







T = TypeVar("T", bound="DataKeyInfo")



@_attrs_define
class DataKeyInfo:
    """ One data encryption key in the ring.

        Attributes:
            id (str): `dek-…`.
            kek_id (str): The KEK that wraps it now (`local:…`, `gcp-kms:…`, `aws-kms:…`):
                one other than the status's `kek_id` is a key waiting for a rewrap.
            created_at (str): When it was made (RFC 3339).
            active (bool): The key new values are sealed with.
            recoverable (bool): Whether it is also wrapped to the recovery key set now.
     """

    id: str
    kek_id: str
    created_at: str
    active: bool
    recoverable: bool
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        id = self.id

        kek_id = self.kek_id

        created_at = self.created_at

        active = self.active

        recoverable = self.recoverable


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "id": id,
            "kek_id": kek_id,
            "created_at": created_at,
            "active": active,
            "recoverable": recoverable,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        id = d.pop("id")

        kek_id = d.pop("kek_id")

        created_at = d.pop("created_at")

        active = d.pop("active")

        recoverable = d.pop("recoverable")

        data_key_info = cls(
            id=id,
            kek_id=kek_id,
            created_at=created_at,
            active=active,
            recoverable=recoverable,
        )


        data_key_info.additional_properties = d
        return data_key_info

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
