from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.effective_setting_view import EffectiveSettingView
  from ..models.node_applied_view import NodeAppliedView





T = TypeVar("T", bound="NodeSettingsView")



@_attrs_define
class NodeSettingsView:
    """ One node's resolved settings, and what its beacon last said it runs on
    (C3b).

        Attributes:
            node (str):
            kind (str):
            known (bool): Whether the admin has seen the node (`/system/services`).
            version (int): The store's version.
            up (bool): Whether its beacon is there now; false for a node never seen.
            restarting (bool): Asked to drain and restart, and not yet back.
            settings (list[EffectiveSettingView]):
            state (None | str | Unset): Its state as its last beacon said (`serving`, `draining`,
                `restarting`, `stopping`, …); none for a node never seen.
            applied (NodeAppliedView | None | Unset):
     """

    node: str
    kind: str
    known: bool
    version: int
    up: bool
    restarting: bool
    settings: list[EffectiveSettingView]
    state: None | str | Unset = UNSET
    applied: NodeAppliedView | None | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.effective_setting_view import EffectiveSettingView # noqa: PLC0415
        from ..models.node_applied_view import NodeAppliedView # noqa: PLC0415
        node = self.node

        kind = self.kind

        known = self.known

        version = self.version

        up = self.up

        restarting = self.restarting

        settings = []
        for settings_item_data in self.settings:
            settings_item = settings_item_data.to_dict()
            settings.append(settings_item)



        state: None | str | Unset
        if isinstance(self.state, Unset):
            state = UNSET
        else:
            state = self.state

        applied: dict[str, Any] | None | Unset
        if isinstance(self.applied, Unset):
            applied = UNSET
        elif isinstance(self.applied, NodeAppliedView):
            applied = self.applied.to_dict()
        else:
            applied = self.applied


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "node": node,
            "kind": kind,
            "known": known,
            "version": version,
            "up": up,
            "restarting": restarting,
            "settings": settings,
        })
        if state is not UNSET:
            field_dict["state"] = state
        if applied is not UNSET:
            field_dict["applied"] = applied

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.effective_setting_view import EffectiveSettingView # noqa: PLC0415
        from ..models.node_applied_view import NodeAppliedView # noqa: PLC0415
        d = dict(src_dict)
        node = d.pop("node")

        kind = d.pop("kind")

        known = d.pop("known")

        version = d.pop("version")

        up = d.pop("up")

        restarting = d.pop("restarting")

        settings = []
        _settings = d.pop("settings")
        for settings_item_data in (_settings):
            settings_item = EffectiveSettingView.from_dict(settings_item_data)



            settings.append(settings_item)


        def _parse_state(data: object) -> None | str | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            return cast(None | str | Unset, data)

        state = _parse_state(d.pop("state", UNSET))


        def _parse_applied(data: object) -> NodeAppliedView | None | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                applied_type_0 = NodeAppliedView.from_dict(data)



                return applied_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(NodeAppliedView | None | Unset, data)

        applied = _parse_applied(d.pop("applied", UNSET))


        node_settings_view = cls(
            node=node,
            kind=kind,
            known=known,
            version=version,
            up=up,
            restarting=restarting,
            settings=settings,
            state=state,
            applied=applied,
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
