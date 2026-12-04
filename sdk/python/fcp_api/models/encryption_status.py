from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.data_key_info import DataKeyInfo





T = TypeVar("T", bound="EncryptionStatus")



@_attrs_define
class EncryptionStatus:
    """ Snapshot of a backend's encryption state.

        Attributes:
            enabled (bool): Whether secret columns are sealed on write.
            provider (str): `none`, `local`, `aws-kms` or `gcp-kms`.
            key_ids (list[str]): Every DEK the backend can read with, oldest first.
            sealed_columns (list[str]): `table.column` names that are sealed.
            kek_id (None | str | Unset): Identifier of the key-encryption key wrapping the DEKs.
            active_key_id (None | str | Unset): DEK used for new writes.
            recovery_recipient (None | str | Unset): The recovery key's public half (`age1…`) every key is also wrapped
                to, when one is set (`FCP_RECOVERY_RECIPIENT`).
            keys (list[DataKeyInfo] | Unset): Every key in the ring as stored, oldest first: what wraps it and
                whether the recovery key holds a copy (`docs/KEY_MANAGEMENT.md` K4).
     """

    enabled: bool
    provider: str
    key_ids: list[str]
    sealed_columns: list[str]
    kek_id: None | str | Unset = UNSET
    active_key_id: None | str | Unset = UNSET
    recovery_recipient: None | str | Unset = UNSET
    keys: list[DataKeyInfo] | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.data_key_info import DataKeyInfo # noqa: PLC0415
        enabled = self.enabled

        provider = self.provider

        key_ids = self.key_ids



        sealed_columns = self.sealed_columns



        kek_id: None | str | Unset
        if isinstance(self.kek_id, Unset):
            kek_id = UNSET
        else:
            kek_id = self.kek_id

        active_key_id: None | str | Unset
        if isinstance(self.active_key_id, Unset):
            active_key_id = UNSET
        else:
            active_key_id = self.active_key_id

        recovery_recipient: None | str | Unset
        if isinstance(self.recovery_recipient, Unset):
            recovery_recipient = UNSET
        else:
            recovery_recipient = self.recovery_recipient

        keys: list[dict[str, Any]] | Unset = UNSET
        if not isinstance(self.keys, Unset):
            keys = []
            for keys_item_data in self.keys:
                keys_item = keys_item_data.to_dict()
                keys.append(keys_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "enabled": enabled,
            "provider": provider,
            "key_ids": key_ids,
            "sealed_columns": sealed_columns,
        })
        if kek_id is not UNSET:
            field_dict["kek_id"] = kek_id
        if active_key_id is not UNSET:
            field_dict["active_key_id"] = active_key_id
        if recovery_recipient is not UNSET:
            field_dict["recovery_recipient"] = recovery_recipient
        if keys is not UNSET:
            field_dict["keys"] = keys

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.data_key_info import DataKeyInfo # noqa: PLC0415
        d = dict(src_dict)
        enabled = d.pop("enabled")

        provider = d.pop("provider")

        key_ids = cast(list[str], d.pop("key_ids"))


        sealed_columns = cast(list[str], d.pop("sealed_columns"))


        def _parse_kek_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        kek_id = _parse_kek_id(d.pop("kek_id", UNSET))


        def _parse_active_key_id(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        active_key_id = _parse_active_key_id(d.pop("active_key_id", UNSET))


        def _parse_recovery_recipient(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        recovery_recipient = _parse_recovery_recipient(d.pop("recovery_recipient", UNSET))


        _keys = d.pop("keys", UNSET)
        keys: list[DataKeyInfo] | Unset = UNSET
        if _keys is not UNSET:
            keys = []
            for keys_item_data in _keys:
                keys_item = DataKeyInfo.from_dict(keys_item_data)



                keys.append(keys_item)


        encryption_status = cls(
            enabled=enabled,
            provider=provider,
            key_ids=key_ids,
            sealed_columns=sealed_columns,
            kek_id=kek_id,
            active_key_id=active_key_id,
            recovery_recipient=recovery_recipient,
            keys=keys,
        )


        encryption_status.additional_properties = d
        return encryption_status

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
