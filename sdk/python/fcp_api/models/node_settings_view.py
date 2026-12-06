from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from typing import cast

if TYPE_CHECKING:
  from ..models.effective_setting_view import EffectiveSettingView





T = TypeVar("T", bound="NodeSettingsView")



@_attrs_define
class NodeSettingsView:
    """ One node's resolved settings. Its applied version, pending restarts and
    drift come with delivery (C3).

        Attributes:
            node (str):
            kind (str):
            known (bool): Whether the admin has seen the node (`/system/services`).
            version (int):
            settings (list[EffectiveSettingView]):
     """

    node: str
    kind: str
    known: bool
    version: int
    settings: list[EffectiveSettingView]
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.effective_setting_view import EffectiveSettingView # noqa: PLC0415
        node = self.node

        kind = self.kind

        known = self.known

        version = self.version

        settings = []
        for settings_item_data in self.settings:
            settings_item = settings_item_data.to_dict()
            settings.append(settings_item)




        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "node": node,
            "kind": kind,
            "known": known,
            "version": version,
            "settings": settings,
        })

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.effective_setting_view import EffectiveSettingView # noqa: PLC0415
        d = dict(src_dict)
        node = d.pop("node")

        kind = d.pop("kind")

        known = d.pop("known")

        version = d.pop("version")

        settings = []
        _settings = d.pop("settings")
        for settings_item_data in (_settings):
            settings_item = EffectiveSettingView.from_dict(settings_item_data)



            settings.append(settings_item)


        node_settings_view = cls(
            node=node,
            kind=kind,
            known=known,
            version=version,
            settings=settings,
        )


        node_settings_view.additional_properties = d
        return node_settings_view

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
