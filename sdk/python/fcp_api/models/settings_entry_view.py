from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..models.layer import Layer
from ..types import UNSET, Unset






T = TypeVar("T", bound="SettingsEntryView")



@_attrs_define
class SettingsEntryView:
    """ One key of a change, as kept.

        Attributes:
            layer (Layer): Where a value is set, from lowest to highest.
            target (str):
            service (str):
            key (str):
            secret (bool): A secret's values are never kept, only whether it was set.
            old_set (bool):
            new_set (bool):
            old_value (Any | Unset):
            new_value (Any | Unset):
     """

    layer: Layer
    target: str
    service: str
    key: str
    secret: bool
    old_set: bool
    new_set: bool
    old_value: Any | Unset = UNSET
    new_value: Any | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        layer = self.layer.value

        target = self.target

        service = self.service

        key = self.key

        secret = self.secret

        old_set = self.old_set

        new_set = self.new_set

        old_value = self.old_value

        new_value = self.new_value


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "layer": layer,
            "target": target,
            "service": service,
            "key": key,
            "secret": secret,
            "old_set": old_set,
            "new_set": new_set,
        })
        if old_value is not UNSET:
            field_dict["old_value"] = old_value
        if new_value is not UNSET:
            field_dict["new_value"] = new_value

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        d = dict(src_dict)
        layer = Layer(d.pop("layer"))




        target = d.pop("target")

        service = d.pop("service")

        key = d.pop("key")

        secret = d.pop("secret")

        old_set = d.pop("old_set")

        new_set = d.pop("new_set")

        old_value = d.pop("old_value", UNSET)

        new_value = d.pop("new_value", UNSET)

        settings_entry_view = cls(
            layer=layer,
            target=target,
            service=service,
            key=key,
            secret=secret,
            old_set=old_set,
            new_set=new_set,
            old_value=old_value,
            new_value=new_value,
        )


        settings_entry_view.additional_properties = d
        return settings_entry_view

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
