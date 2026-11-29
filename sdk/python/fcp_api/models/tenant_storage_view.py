from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.tenant_storage_view_kinds import TenantStorageViewKinds





T = TypeVar("T", bound="TenantStorageView")



@_attrs_define
class TenantStorageView:
    """ A tenant's storage, by kind.

        Attributes:
            tenant_id (str):
            total_bytes (int):
            kinds (TenantStorageViewKinds): By kind: recordings, voicemail, conference_recordings, prompts,
                captures, exports.
     """

    tenant_id: str
    total_bytes: int
    kinds: TenantStorageViewKinds
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.tenant_storage_view_kinds import TenantStorageViewKinds # noqa: PLC0415
        tenant_id = self.tenant_id

        total_bytes = self.total_bytes

        kinds = self.kinds.to_dict()


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "tenant_id": tenant_id,
            "total_bytes": total_bytes,
            "kinds": kinds,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.tenant_storage_view_kinds import TenantStorageViewKinds # noqa: PLC0415
        d = dict(src_dict)
        tenant_id = d.pop("tenant_id")

        total_bytes = d.pop("total_bytes")

        kinds = TenantStorageViewKinds.from_dict(d.pop("kinds"))




        tenant_storage_view = cls(
            tenant_id=tenant_id,
            total_bytes=total_bytes,
            kinds=kinds,
        )


        tenant_storage_view.additional_properties = d
        return tenant_storage_view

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
