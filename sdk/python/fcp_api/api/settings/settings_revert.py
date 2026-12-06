from http import HTTPStatus
from typing import Any, cast
from urllib.parse import quote

import httpx

from ...client import AuthenticatedClient, Client
from ...types import Response, UNSET
from ... import errors

from ...models.error_response import ErrorResponse
from ...models.revert_input import RevertInput
from ...models.settings_saved_view import SettingsSavedView
from typing import cast



def _get_kwargs(
    change: int,
    *,
    body: RevertInput,

) -> dict[str, Any]:
    headers: dict[str, Any] = {}


    

    

    _kwargs: dict[str, Any] = {
        "method": "post",
        "url": "/api/v1/system/settings/history/{change}/revert".format(change=quote(str(change), safe=""),),
    }

    _kwargs["json"] = body.to_dict()

    headers["Content-Type"] = "application/json"

    _kwargs["headers"] = headers
    return _kwargs



def _parse_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> ErrorResponse | SettingsSavedView:
    if response.status_code == 200:
        response_200 = SettingsSavedView.from_dict(response.json())



        return response_200

    response_default = ErrorResponse.from_dict(response.json())



    return response_default



def _build_response(*, client: AuthenticatedClient | Client, response: httpx.Response) -> Response[ErrorResponse | SettingsSavedView]:
    return Response(
        status_code=HTTPStatus(response.status_code),
        content=response.content,
        headers=response.headers,
        parsed=_parse_response(client=client, response=response),
    )


def sync_detailed(
    change: int,
    *,
    client: AuthenticatedClient | Client,
    body: RevertInput,

) -> Response[ErrorResponse | SettingsSavedView]:
    """ POST /system/settings/history/{change}/revert — a new change that puts
    each key the change wrote back as it was, checked as any change is.

    Args:
        change (int):
        body (RevertInput): How to revert a change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSavedView]
     """


    kwargs = _get_kwargs(
        change=change,
body=body,

    )

    response = client.get_httpx_client().request(
        **kwargs,
    )

    return _build_response(client=client, response=response)

def sync(
    change: int,
    *,
    client: AuthenticatedClient | Client,
    body: RevertInput,

) -> ErrorResponse | SettingsSavedView | None:
    """ POST /system/settings/history/{change}/revert — a new change that puts
    each key the change wrote back as it was, checked as any change is.

    Args:
        change (int):
        body (RevertInput): How to revert a change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSavedView
     """


    return sync_detailed(
        change=change,
client=client,
body=body,

    ).parsed

async def asyncio_detailed(
    change: int,
    *,
    client: AuthenticatedClient | Client,
    body: RevertInput,

) -> Response[ErrorResponse | SettingsSavedView]:
    """ POST /system/settings/history/{change}/revert — a new change that puts
    each key the change wrote back as it was, checked as any change is.

    Args:
        change (int):
        body (RevertInput): How to revert a change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        Response[ErrorResponse | SettingsSavedView]
     """


    kwargs = _get_kwargs(
        change=change,
body=body,

    )

    response = await client.get_async_httpx_client().request(
        **kwargs
    )

    return _build_response(client=client, response=response)

async def asyncio(
    change: int,
    *,
    client: AuthenticatedClient | Client,
    body: RevertInput,

) -> ErrorResponse | SettingsSavedView | None:
    """ POST /system/settings/history/{change}/revert — a new change that puts
    each key the change wrote back as it was, checked as any change is.

    Args:
        change (int):
        body (RevertInput): How to revert a change.

    Raises:
        errors.UnexpectedStatus: If the server returns an undocumented status code and Client.raise_on_unexpected_status is True.
        httpx.TimeoutException: If the request takes longer than Client.timeout.

    Returns:
        ErrorResponse | SettingsSavedView
     """


    return (await asyncio_detailed(
        change=change,
client=client,
body=body,

    )).parsed
