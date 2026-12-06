from __future__ import annotations

from collections.abc import Mapping
from typing import Any, TypeVar, BinaryIO, TextIO, TYPE_CHECKING, Generator

from attrs import define as _attrs_define
from attrs import field as _attrs_field

from ..types import UNSET, Unset

from ..types import UNSET, Unset
from typing import cast

if TYPE_CHECKING:
  from ..models.settings_change_view import SettingsChangeView
  from ..models.settings_conflict_view import SettingsConflictView





T = TypeVar("T", bound="SettledView")



@_attrs_define
class SettledView:
    """ A settled conflict, and the change that set its value.

        Attributes:
            conflict (SettingsConflictView): A disagreement to settle (§2.7).
            change (None | SettingsChangeView | Unset):
     """

    conflict: SettingsConflictView
    change: None | SettingsChangeView | Unset = UNSET
    additional_properties: dict[str, Any] = _attrs_field(init=False, factory=dict)





    def to_dict(self) -> dict[str, Any]:
        from ..models.settings_change_view import SettingsChangeView # noqa: PLC0415
        from ..models.settings_conflict_view import SettingsConflictView # noqa: PLC0415
        conflict = self.conflict.to_dict()

        change: dict[str, Any] | None | Unset
        if isinstance(self.change, Unset):
            change = UNSET
        elif isinstance(self.change, SettingsChangeView):
            change = self.change.to_dict()
        else:
            change = self.change


        field_dict: dict[str, Any] = {}
        field_dict.update(self.additional_properties)
        field_dict.update({
            "conflict": conflict,
        })
        if change is not UNSET:
            field_dict["change"] = change

        return field_dict



    @classmethod
    def from_dict(cls: type[T], src_dict: Mapping[str, Any]) -> T:
        from ..models.settings_change_view import SettingsChangeView # noqa: PLC0415
        from ..models.settings_conflict_view import SettingsConflictView # noqa: PLC0415
        d = dict(src_dict)
        conflict = SettingsConflictView.from_dict(d.pop("conflict"))




        def _parse_change(data: object) -> None | SettingsChangeView | Unset:
            if data is None:
                return data
            if isinstance(data, Unset):
                return data
            try:
                if not isinstance(data, dict):
                    raise TypeError()
                change_type_0 = SettingsChangeView.from_dict(data)



                return change_type_0
            except (TypeError, ValueError, AttributeError, KeyError):
                pass
            return cast(None | SettingsChangeView | Unset, data)

        change = _parse_change(d.pop("change", UNSET))


        settled_view = cls(
            conflict=conflict,
            change=change,
        )


        settled_view.additional_properties = d
        return settled_view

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
